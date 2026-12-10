//! The plugin manager: every plugin's state, when each of its resources
//! syncs, the runs themselves, and the events they publish.
//!
//! - [`schedule`]: one task wakes at the earliest due time and starts runs, up
//!   to `max_concurrent_per_plugin` per plugin; a semaphore keeps `max_concurrent`
//!   calls at once.
//! - [`run`]: one run of one resource: settings, commands and secrets checks,
//!   pages, outcome.
//! - [`status`]: the [`PluginStatus`] the API and events carry.
//! - [`commands`]: the command-line programs a built-in plugin depends on:
//!   checks before runs (and, for a plugin without resources, when its status
//!   is read), installs on request, and runs for the daemon's own code.
//!
//! Secrets come from the [`SecretSource`] the manager is started with, as it
//! is: the daemon gives it the secrets service ([`crate::secrets`]), made
//! from the same plugins and with the same [`CommandFinder`], which runs a
//! built-in plugin's `from_command`. The secrets a command's `env` names come
//! from it too, before the command runs. The service is lent a weak
//! [`PluginsView`] of the manager, never the manager itself.
//!
//! Scheduling uses tokio's clock; the times it stores come from a wall clock,
//! which tests replace. Timeouts and dropped futures cancel cooperative HTTP
//! calls via `CallCancel`, and disabling, new settings and shutdown take effect
//! between pages.

mod actions;
mod commands;
mod page;
mod run;
mod schedule;
mod sign_in;
mod status;
mod vocabulary;

pub(crate) use commands::missing_command;
pub use sign_in::PluginSignIn;
pub(crate) use status::{clean_message, clean_text};

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;
use smithagents_core::agent::{MAX_BRANCH_BYTES, MAX_REPOSITORY_BYTES};
use smithagents_core::event::EventKind;
use smithagents_core::overrides::PluginVocabulary;
use smithagents_core::plugin::{
    Catalog, CatalogPlugin, ItemsPage, MissingCommand, PluginStatus, ToolInfo,
};
use smithagents_plugin_host::{
    CommandFinder, CommandRun, CommandRunError, CommandState, HostServices, HttpPolicy,
    InstallError, MiseInstaller, PluginRuntime, Secret, SecretSource, ServicesError, Unresolved,
};
use smithagents_plugin_protocol::{
    split_schema, stored_schema, CommandDecl, FieldType, Filter, FilterError, HostMode, IconDecl,
    Manifest, ResourceDecl, Role, Shape, SortDecl, SortDir, ToolDecl, BUILT_IN_FIELDS,
    FILTER_GRAMMAR,
};
use tokio::sync::{watch, Notify, Semaphore};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::agents::{self, AgentProvider};
use super::hosts::{self, HostClaims, HostHolder};
use super::isolation::{self, IsolationProvider};
use super::{settings, LoadedIcon, Origin};
use crate::events::EventBus;
use crate::monitors::{Declared, Watched};
use crate::record_links::{LinkKeys, MAX_WORKTREE_BYTES};
use crate::sandbox::AdapterWords;
use crate::store::{ItemsQuery, PluginConfig, Store, StoreError, SyncState};
use vocabulary::Effective;

/// How long `shutdown` waits for runs in flight.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);
/// The longest delay before a resource is due again (a rate limit can ask for
/// up to `u32::MAX` seconds); keeps stored times within four-digit years.
const MAX_DELAY: Duration = Duration::from_secs(u32::MAX as u64);
/// The load failure of a plugin whose rows the store could not read at start.
pub(super) const UNREADABLE_STATE: &str = "this plugin's stored state could not be read";
/// The most values [`PluginManager::values`] gives.
const MAX_VALUES: u32 = 200;
/// What a listing's `parent` is called in a refusal of it.
const PARENT: &str = "parent";
/// The members of every item a listing sorts by without a declaration.
const BUILT_IN_SORTS: [&str; 2] = ["title", "updated_at"];

#[derive(Debug, Clone)]
pub struct ManagerConfig {
    /// Plugin calls running at once, across all plugins.
    pub max_concurrent: usize,
    /// Resources of a single plugin syncing at once (clamped to at least 1).
    pub max_concurrent_per_plugin: usize,
    /// Pages one run may fetch before it waits for the next interval.
    pub pages_per_run: u32,
    /// The first retry delay after a failure; it doubles with each failure.
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    pub http: HttpPolicy,
    /// Where built-in plugins' command-line programs are looked for.
    pub commands: CommandFinder,
    /// The daemon's home: the folder an action's command runs in when its
    /// binding gives no absolute one. `None`: `/`.
    pub home: Option<PathBuf>,
    /// What an install of a command installs when `commands` finds no mise.
    /// The default, [`MiseInstaller::none`], installs no mise anywhere: the
    /// daemon gives the published one for its own home.
    pub mise: MiseInstaller,
    /// The sandbox adapters this build has, by kind with what each wraps.
    /// An isolation provider is honoured only for a kind named here.
    pub isolation_adapters: Vec<AdapterWords>,
}

impl Default for ManagerConfig {
    fn default() -> ManagerConfig {
        ManagerConfig {
            max_concurrent: 8,
            max_concurrent_per_plugin: 2,
            pages_per_run: 20,
            backoff_min: Duration::from_secs(30),
            backoff_max: Duration::from_secs(30 * 60),
            http: HttpPolicy::default(),
            commands: agents::default_finder(),
            home: None,
            mise: MiseInstaller::none(),
            isolation_adapters: Vec::new(),
        }
    }
}

/// How a loaded plugin executes syncs and actions.
#[derive(Clone)]
pub enum PluginBackend {
    /// Executable plugin code (`WasmRuntime` in production; `LinkedRuntime` in Rust tests).
    Code(Arc<dyn PluginRuntime>),
    /// Manifest-only built-in plugin (`workbrokr`): resources and actions run declared commands.
    Command,
    /// Manifest-only embedded plugin (`feedback`, `claude-code`, `agy`, `codex`): no resources.
    ManifestOnly,
}

impl fmt::Debug for PluginBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PluginBackend::Code(rt) => f.debug_tuple("Code").field(&rt.mode()).finish(),
            PluginBackend::Command => f.write_str("Command"),
            PluginBackend::ManifestOnly => f.write_str("ManifestOnly"),
        }
    }
}

/// A discovered plugin and its backend, or why the backend could not be built.
pub struct LoadedPlugin {
    pub manifest: Manifest,
    pub origin: Origin,
    pub backend: Result<PluginBackend, String>,
    /// The icon files that loaded ([`Discovered::icons`](super::Discovered::icons)).
    pub icons: Vec<LoadedIcon>,
    /// What loaded but is not honoured, such as an icon file that was
    /// refused ([`Discovered::notes`](super::Discovered::notes)).
    pub notes: Vec<String>,
}

/// Why the manager did not do what it was asked. Every variant's text and
/// `Debug` may be logged: none carries a secret's value, what a command
/// printed, or the secrets service's sentence (see [`Self::CommandSecret`]).
#[derive(thiserror::Error)]
pub enum ManagerError {
    #[error("no such plugin")]
    UnknownPlugin,
    #[error("the plugin has no such resource")]
    UnknownResource,
    /// Disabled, or unable to run: it failed to load or was stopped.
    #[error("the plugin is disabled or cannot run")]
    Disabled,
    #[error("this resource is syncing now")]
    Busy,
    #[error("invalid settings: {0}")]
    InvalidSettings(String),
    /// Only a built-in plugin's commands are installed, checked on request or
    /// run.
    #[error("the daemon does not install, check or run an installed plugin's commands")]
    NotAllowed,
    #[error("the plugin declares no such command")]
    UnknownCommand,
    /// A rail tool the plugin does not declare.
    #[error("the plugin declares no such tool")]
    UnknownTool,
    /// The icon asked for is a catalog name, is absent, or is a file that
    /// was refused when the plugin loaded.
    #[error("this icon is not a file")]
    NoIconFile,
    /// Another install runs: one at a time in the whole daemon.
    #[error("a command-line program is being installed now")]
    InstallInProgress,
    #[error(transparent)]
    Install(InstallError),
    /// A declared command ran and did not answer; see
    /// [`PluginManager::run_command`]. Carries nothing the command printed.
    #[error(transparent)]
    Command(CommandRunError),
    /// A secret the command's `env` names does not resolve; the command did
    /// not run. `key` is the manifest's own `[[secrets]]` key. `sentence` is
    /// the secrets service's, the one the owner's app is shown: it can name
    /// what an entry of `secrets.toml` points at (a variable, a provider), so
    /// only the answer to the holder of the daemon's token carries it (`KEY:
    /// SENTENCE`). The error's text and its `Debug` name the key only, so it
    /// is safe to log as it is.
    #[error("the command's secret {key} did not resolve")]
    CommandSecret { key: String, sentence: String },
    /// A listing's sort is not `title`, `updated_at` or a sortable field of
    /// the resource, or its way is neither `asc` nor `desc`.
    #[error("cannot sort by {0}")]
    InvalidSort(String),
    /// A listing's filter or parent, or a field whose values are asked for,
    /// that the resource's declared fields do not allow.
    #[error(transparent)]
    InvalidFilter(FilterError),
    /// A record of a resource whose shape is not `ticket`: another shape,
    /// none, or one this build does not know.
    #[error("only a ticket's record can become an intent")]
    NotATicket,
    /// The resource has no stored record of that id.
    #[error("the plugin has no stored record with that id")]
    UnknownRecord,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("the plugin declares no such action")]
    UnknownAction,
    /// The records or the resource a start names do not fit the action:
    /// one of a start's fixed sentences.
    #[error("{0}")]
    InvalidTargets(&'static str),
    /// The inputs do not fit the action: [`InputError`]'s text, or that an
    /// input names no stored record of its resource. It names a declared
    /// input at most, never a value or a key the caller sent.
    ///
    /// [`InputError`]: smithagents_plugin_protocol::InputError
    #[error("{0}")]
    InvalidInputs(String),
    /// An open run of the action holds one of the records named.
    #[error("a run of this action on one of these records has not ended")]
    ActionInProgress,
    #[error("no such action run")]
    UnknownRun,
    #[error("no such batch of action runs")]
    UnknownBatch,
    /// The run is running or has ended.
    #[error("only a run that has not started can be cancelled")]
    NotCancellable,
    /// The run does not await a decision ([`ActionRun::approvable`]).
    ///
    /// [`ActionRun::approvable`]: smithagents_core::action::ActionRun::approvable
    #[error("only a run that awaits a decision can be approved: a proposed run not yet approved, or a run in conflict that holds a new plan")]
    NotApprovable,
    /// An approval named no digest, or not the digest of the run's plan.
    #[error("the plan is not the one shown: read the run again and approve what it shows")]
    PlanChanged,
    /// A batch's approval named no run, or a run of another batch: one of
    /// its fixed sentences.
    #[error("{0}")]
    BadApprovals(&'static str),
    /// A task the manager ran a change of an action run on panicked. What
    /// it had saved is saved; the sweep ends a run it left in flight.
    #[error("internal error")]
    Panicked,
    /// An install found no mise with a finder that never looks `mise` up:
    /// the daemon's under SMITHAGENTS_NO_MISE_INSTALL=1
    /// ([`agents::guard_mise_lookup`]), whose installer installs none either.
    /// Its text is [`agents::MISE_TAKEN_AWAY`].
    #[error("{}", agents::MISE_TAKEN_AWAY)]
    MiseTakenAway,
    /// A refused set of overrides: the first refusal's sentence
    /// ([`OverrideError`]'s), which names a resource and a field or a place,
    /// never a label or a value.
    ///
    /// [`OverrideError`]: smithagents_plugin_protocol::OverrideError
    #[error("{0}")]
    InvalidVocabulary(String),
    /// Saved and applied, but some resource's values could not be rebuilt.
    #[error("the overrides are saved, but the stored values could not be rebuilt; the next start rebuilds them")]
    VocabularyNotRebuilt,
}

/// As derived, except `CommandSecret { key: "token", .. }`: its sentence is
/// never shown.
impl fmt::Debug for ManagerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManagerError::UnknownPlugin => f.write_str("UnknownPlugin"),
            ManagerError::UnknownResource => f.write_str("UnknownResource"),
            ManagerError::Disabled => f.write_str("Disabled"),
            ManagerError::Busy => f.write_str("Busy"),
            ManagerError::InvalidSettings(message) => {
                f.debug_tuple("InvalidSettings").field(message).finish()
            }
            ManagerError::NotAllowed => f.write_str("NotAllowed"),
            ManagerError::UnknownCommand => f.write_str("UnknownCommand"),
            ManagerError::UnknownTool => f.write_str("UnknownTool"),
            ManagerError::NoIconFile => f.write_str("NoIconFile"),
            ManagerError::InstallInProgress => f.write_str("InstallInProgress"),
            ManagerError::Install(e) => f.debug_tuple("Install").field(e).finish(),
            ManagerError::Command(e) => f.debug_tuple("Command").field(e).finish(),
            ManagerError::CommandSecret { key, sentence: _ } => f
                .debug_struct("CommandSecret")
                .field("key", key)
                .finish_non_exhaustive(),
            ManagerError::InvalidSort(by) => f.debug_tuple("InvalidSort").field(by).finish(),
            ManagerError::InvalidFilter(e) => f.debug_tuple("InvalidFilter").field(e).finish(),
            ManagerError::NotATicket => f.write_str("NotATicket"),
            ManagerError::UnknownRecord => f.write_str("UnknownRecord"),
            ManagerError::Store(e) => f.debug_tuple("Store").field(e).finish(),
            ManagerError::UnknownAction => f.write_str("UnknownAction"),
            ManagerError::InvalidTargets(message) => {
                f.debug_tuple("InvalidTargets").field(message).finish()
            }
            ManagerError::InvalidInputs(message) => {
                f.debug_tuple("InvalidInputs").field(message).finish()
            }
            ManagerError::ActionInProgress => f.write_str("ActionInProgress"),
            ManagerError::UnknownRun => f.write_str("UnknownRun"),
            ManagerError::UnknownBatch => f.write_str("UnknownBatch"),
            ManagerError::NotCancellable => f.write_str("NotCancellable"),
            ManagerError::NotApprovable => f.write_str("NotApprovable"),
            ManagerError::PlanChanged => f.write_str("PlanChanged"),
            ManagerError::BadApprovals(message) => {
                f.debug_tuple("BadApprovals").field(message).finish()
            }
            ManagerError::Panicked => f.write_str("Panicked"),
            ManagerError::MiseTakenAway => f.write_str("MiseTakenAway"),
            ManagerError::InvalidVocabulary(message) => {
                f.debug_tuple("InvalidVocabulary").field(message).finish()
            }
            ManagerError::VocabularyNotRebuilt => f.write_str("VocabularyNotRebuilt"),
        }
    }
}

/// What a caller asks of a listing, as text from a request.
#[derive(Debug, Default, Clone)]
pub struct ItemsRequest {
    /// Clamped to 1 to 200.
    pub limit: u32,
    /// The `next` token of an earlier page of the same query.
    pub after: Option<String>,
    /// Text the title holds, ignoring case. Empty is no search.
    pub q: Option<String>,
    /// `field` (ascending), `field:asc` or `field:desc`, where `field` is
    /// `title`, `updated_at` or a sortable field. `None` is
    /// [`SortDecl::default`], as for a view that declares no sort.
    pub sort: Option<String>,
    /// An object of field key to condition, as [`Filter::parse`] reads it.
    pub filter: Option<Value>,
    /// A record id: only the records whose parent field names it.
    pub parent: Option<String>,
}

/// What a ticket gives an intent, read by its fields' roles; a role field
/// whose value is not a non-empty string is `None`.
///
/// Every member is the plugin's text as it stored it, which for many
/// plugins strangers wrote (anyone can open an issue): neither bounded nor
/// cleaned here. [`crate::record_intent::ticket_seed`] cleans and bounds what
/// it uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub title: String,
    /// The `reference` role's: what people call the record (`#7`).
    pub reference: Option<String>,
    /// The `body` role's: the long description.
    pub body: Option<String>,
    /// The record's own `url`.
    pub url: Option<String>,
    /// The `repository` role's: a repository's identity,
    /// `<host>/<owner>/<name>` in lower case.
    pub repository: Option<String>,
}

/// What one check of a built-in plugin's commands found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandsChecked {
    /// When the check ended, on the manager's wall clock.
    pub checked_at: DateTime<Utc>,
    /// Each command's state, by its `name`, in the manifest's order.
    pub states: Vec<(String, CommandState)>,
}

/// Where the manager reads the time it stores and publishes.
pub type WallClock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// Owns every plugin. Cheap to clone; clones share one manager.
#[derive(Clone)]
pub struct PluginManager {
    inner: Arc<Inner>,
}

/// What the secrets service may ask of the manager without keeping it alive
/// ([`PluginManager::view`]). The manager holds the service as its secret
/// source, so the service holds the manager only weakly: there is no loop,
/// and once every [`PluginManager`] is dropped the view answers `false` to
/// everything. A call holds the manager only while it runs.
///
/// No call asks the secrets service anything, and none holds a lock
/// of the manager's across a call into the service: the service may ask the
/// view from inside its own work (a check, a provider's resolution).
#[derive(Clone)]
pub struct PluginsView(Weak<Inner>);

impl PluginsView {
    /// Whether the plugin `id`'s commands may run now, by
    /// [`PluginManager::run_command`]'s rule: built in, loaded and allowed to
    /// run, enabled, not stopped, and the manager not shut down. Needing
    /// setup, settings or a secret does not count. False for an unknown id
    /// and when the manager is gone.
    pub fn commands_usable(&self, id: &str) -> bool {
        let Some(inner) = self.0.upgrade() else {
            return false;
        };
        inner.plugins.get(id).is_some_and(|plugin| {
            commands::builtin(plugin).is_ok() && inner.commands_usable(plugin).is_ok()
        })
    }

    /// Whether the plugin `id` is known and disabled (its `enabled` is
    /// false). False for an enabled plugin whose commands may not run for
    /// another reason, for an unknown id and when the manager is gone. Runs
    /// nothing; asks the secrets service nothing.
    pub fn disabled(&self, id: &str) -> bool {
        let Some(inner) = self.0.upgrade() else {
            return false;
        };
        inner
            .plugins
            .get(id)
            .is_some_and(|plugin| !plugin.live().enabled)
    }

    /// Renews `id` as enabling does when it is held in `needs_auth` because a
    /// secret it declares did not resolve (loaded, allowed to run, enabled,
    /// not stopped, its settings valid, and the manager not shutting down):
    /// its problem and failures forgotten, its last command check dropped and
    /// every resource due now; its sync rows saved, the scheduler woken and
    /// its status published. Whether it did. A plugin in any other state is
    /// left as it is, one whose own service refused its credentials among
    /// them, and so is everything when the manager is gone. Its secrets are
    /// not forgotten: the service renews after it resolved them.
    ///
    /// Two renewals at once renew once: the second finds the plugin no longer
    /// held and answers `false`.
    pub async fn renew_held(&self, id: &str) -> bool {
        let Some(inner) = self.0.upgrade() else {
            return false;
        };
        match inner.plugins.get(id) {
            Some(plugin) => inner.renew_held(plugin).await,
            None => false,
        }
    }

    /// The hosts git is given the secret `key` of plugin `plugin` for, while
    /// that plugin is on and can run: those the plugin holds whose
    /// `[provides.host] git` names it, by name. Empty for none, for an unknown
    /// plugin and when the manager is gone. Reads only what was fixed at
    /// start: no lock, no call into the secrets service.
    pub fn git_hosts(&self, plugin: &str, key: &str) -> Vec<String> {
        self.0
            .upgrade()
            .map(|inner| inner.hosts.git_hosts_of_secret(plugin, key))
            .unwrap_or_default()
    }
}

struct Inner {
    store: Store,
    bus: EventBus,
    secrets: Arc<dyn SecretSource>,
    clock: WallClock,
    pages_per_run: u32,
    backoff_min: Duration,
    backoff_max: Duration,
    /// Fixed after `start`, sorted by id.
    plugins: BTreeMap<String, Managed>,
    /// One permit per call allowed at once; closed at shutdown.
    permits: Arc<Semaphore>,
    /// Maximum resources of one plugin allowed to sync concurrently.
    max_concurrent_per_plugin: usize,
    /// Wakes the scheduler: a run ended, or a plugin or resource changed.
    wake: Arc<Notify>,
    /// Runs started and not yet ended.
    active: watch::Sender<usize>,
    commands: CommandFinder,
    /// An install runs; see [`commands::install`].
    installing: AtomicBool,
    next_token: AtomicU64,
    stopping: AtomicBool,
    scheduler: Mutex<Option<JoinHandle<()>>>,
    /// The agent providers honoured, in load order; fixed after `start`.
    agents: Vec<AgentProvider>,
    /// The isolation providers honoured, in load order; fixed after `start`.
    isolation: Vec<IsolationProvider>,
    /// Which plugin holds each git host; fixed after `start`.
    hosts: HostClaims,
    /// The runs of plugin actions: which records open runs hold, and the
    /// places runs are carried out in.
    actions: actions::ActionsState,
    /// What an install installs when no mise is found ([`ManagerConfig::mise`]).
    mise: MiseInstaller,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // The scheduler holds only a weak handle; let it notice and end.
        self.wake.notify_one();
    }
}

/// One plugin as the manager holds it.
struct Managed {
    id: String,
    manifest: Manifest,
    origin: Origin,
    loaded: Result<Loaded, String>,
    /// The icon files that loaded ([`LoadedPlugin::icons`]).
    icons: Vec<LoadedIcon>,
    /// What loaded but is not honoured: the manifest's notes, then the load
    /// notes, then why its `[provides.agent]`, `[provides.isolation]` or
    /// `[provides.host]` is not honoured (and which of its words are left
    /// out), each through [`clean_message`].
    not_honoured: Vec<String>,
    /// Its stored configuration or sync state could not be read at start.
    /// While set it shows as `LoadFailed`, never runs, and nothing writes
    /// its rows; enabling it or giving it settings replaces them with fresh
    /// ones ([`Inner::repair`]) and clears this.
    unreadable_state: AtomicBool,
    /// An installed plugin that declares command-line programs: running a
    /// program a third-party manifest names needs an approval that does not
    /// exist yet, so it never runs.
    unapproved_commands: bool,
    live: Mutex<Live>,
    /// The manifest as this daemon reads the plugin's records: its own with
    /// this daemon's overrides applied. Replaced as a whole; never held across
    /// an `.await`.
    vocabulary: Mutex<Arc<Effective>>,
    /// Serialises writes of the plugin's configuration.
    config_writes: tokio::sync::Mutex<()>,
    /// Serialises writes of the plugin's sync rows (cursor and state), so the
    /// last write always carries the newest state.
    sync_writes: tokio::sync::Mutex<()>,
    /// This run has looked its agent command up with no flag giving its
    /// file, and logged so ([`commands::note_lookup`]).
    looked_up: AtomicBool,
}

struct Loaded {
    backend: PluginBackend,
    services: Arc<HostServices>,
}

/// An icon a plugin or a tool shows; see [`Managed::shown_icon`].
enum ShownIcon<'a> {
    /// A name from the app's catalog.
    Name(&'a str),
    /// A file that loaded.
    File(&'a LoadedIcon),
}

/// The parts of a plugin that change. Never held across an `.await`.
struct Live {
    enabled: bool,
    /// As stored: what the user gave, without defaults.
    settings: Value,
    /// Why the stored settings do not validate, if they do not.
    settings_error: Option<String>,
    problem: Option<Problem>,
    /// Bumped by new settings and by enabling: a run that started before
    /// stops after its current call, and its outcome does not hold the plugin.
    generation: u64,
    /// In manifest order.
    resources: Vec<ResourceLive>,
    /// The answer of the last check of the plugin's commands, and the check
    /// that runs now; see [`commands::checked`].
    command_checks: commands::CommandChecks,
}

/// What stops a plugin from syncing on schedule.
// Each is what the plugin needs before it syncs again: the prefix is the meaning.
#[allow(clippy::enum_variant_names)]
enum Problem {
    /// Until the settings change, it is enabled again, or `sync_now`.
    NeedsAuth {
        missing: Vec<String>,
        message: String,
    },
    /// Until the settings change or it is enabled again; `sync_now` is
    /// refused meanwhile.
    NeedsSettings { message: String },
    /// A command is missing or too old. Until the settings change, it is
    /// enabled again, `sync_now`, or a command is installed.
    NeedsSetup {
        commands: Vec<MissingCommand>,
        message: String,
    },
}

struct ResourceLive {
    kind: String,
    interval: Duration,
    /// Mirrors the stored row; written through [`Inner::persist`].
    sync: SyncState,
    due: Instant,
    /// Asked for by `sync_now`: runs next, even while the plugin needs auth.
    /// Also asked for by an action's run that handed requests to the
    /// service ([`Inner::request_sync`]), only while the plugin is not held.
    forced: bool,
    /// Token of this resource's active run, if syncing right now.
    running: Option<u64>,
    /// Bumped whenever a parent-resource delete cascades a restart onto this resource.
    listing_generation: u64,
}

impl Managed {
    fn live(&self) -> MutexGuard<'_, Live> {
        // No code holding the lock leaves `Live` inconsistent if it panics.
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The effective declaration now. The lock is held only to clone the
    /// `Arc`.
    fn effective(&self) -> Arc<Effective> {
        Arc::clone(
            &self
                .vocabulary
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Loaded, and allowed to run.
    fn can_run(&self) -> bool {
        self.loaded.is_ok() && !self.unapproved_commands && !self.is_unreadable()
    }

    /// Its stored state could not be read and has not been replaced yet.
    fn is_unreadable(&self) -> bool {
        self.unreadable_state.load(Ordering::SeqCst)
    }

    /// The icon the plugin shows (`tool` `None`), or its tool `tool`: the
    /// tool's own, else, when the tool names none or its file was refused,
    /// the plugin's. `None` is no icon (the app draws its generic one). The
    /// one rule for both the icon a status names and the file a route
    /// serves, so that the two always agree.
    fn shown_icon<'a>(&'a self, tool: Option<&'a ToolDecl>) -> Option<ShownIcon<'a>> {
        let own = || self.declared_icon(self.manifest.icon(), None);
        match tool {
            None => own(),
            Some(t) => self
                .declared_icon(t.icon.as_ref(), Some(&t.id))
                .or_else(own),
        }
    }

    /// What `decl` shows as the icon of `owner` (a tool's id, or `None` for
    /// the plugin): a catalog name, or the file if it loaded. A file that
    /// was refused, and a form this build does not know, show nothing.
    fn declared_icon<'a>(
        &'a self,
        decl: Option<&'a IconDecl>,
        owner: Option<&str>,
    ) -> Option<ShownIcon<'a>> {
        match decl? {
            IconDecl::Name(name) => Some(ShownIcon::Name(name)),
            IconDecl::File { .. } => self
                .icons
                .iter()
                .find(|icon| icon.tool.as_deref() == owner)
                .map(ShownIcon::File),
            _ => None,
        }
    }

    /// Clears `running` on resource `kind` if run `token` still holds it.
    fn end_run(&self, kind: &str, token: u64) {
        let mut live = self.live();
        if let Some(r) = live.resource_mut(kind) {
            if r.running == Some(token) {
                r.running = None;
            }
        }
    }
}

impl Live {
    fn resource(&self, kind: &str) -> Option<&ResourceLive> {
        self.resources.iter().find(|r| r.kind == kind)
    }

    fn resource_mut(&mut self, kind: &str) -> Option<&mut ResourceLive> {
        self.resources.iter_mut().find(|r| r.kind == kind)
    }

    fn running_count(&self) -> usize {
        self.resources
            .iter()
            .filter(|r| r.running.is_some())
            .count()
    }

    /// Why the plugin needs settings, if it does: its stored settings do not
    /// validate, or a run was told so by the plugin.
    fn settings_problem(&self) -> Option<&str> {
        if let Some(message) = &self.settings_error {
            return Some(message);
        }
        match &self.problem {
            Some(Problem::NeedsSettings { message }) => Some(message),
            Some(Problem::NeedsAuth { .. } | Problem::NeedsSetup { .. }) | None => None,
        }
    }

    /// New settings or enabling: forget failures, auth, settings and setup
    /// problems and the last command check, and make everything due now.
    fn reset(&mut self, now: Instant, wall: DateTime<Utc>) {
        self.generation += 1;
        self.problem = None;
        self.command_checks.forget();
        for r in &mut self.resources {
            r.sync.failures = 0;
            r.sync.next_due_at = Some(wall);
            r.due = now;
        }
    }
}

/// `now + d`, with `d` capped at [`MAX_DELAY`].
fn later(now: Instant, d: Duration) -> Instant {
    let d = d.min(MAX_DELAY);
    now.checked_add(d).unwrap_or(now)
}

fn wall_after(wall: DateTime<Utc>, d: Duration) -> DateTime<Utc> {
    TimeDelta::from_std(d.min(MAX_DELAY))
        .ok()
        .and_then(|d| wall.checked_add_signed(d))
        .unwrap_or(wall)
}

/// The instant a stored due time stands for; due now if it is past or absent.
fn due_from(next_due_at: Option<DateTime<Utc>>, now: Instant, wall: DateTime<Utc>) -> Instant {
    match next_due_at.and_then(|at| (at - wall).to_std().ok()) {
        Some(wait) => later(now, wait),
        None => now,
    }
}

/// A fixed sentence: the error's own text would quote the manifest.
fn services_failure(e: &ServicesError) -> &'static str {
    match e {
        ServicesError::BadHost(_) => "a host the plugin declares cannot be used",
        ServicesError::Client(_) => "the plugin's HTTP client cannot be built",
    }
}

/// A listing's sort, `field`, `field:asc` or `field:desc`, where `field` is
/// `title`, `updated_at` or a sortable field of `decl`. Without a way it is
/// ascending.
fn parse_sort<'r>(decl: &ResourceDecl, raw: &'r str) -> Result<(&'r str, SortDir), ManagerError> {
    let (key, dir) = match raw.split_once(':') {
        None => (raw, SortDir::Asc),
        Some((key, "asc")) => (key, SortDir::Asc),
        Some((key, "desc")) => (key, SortDir::Desc),
        Some(_) => return Err(ManagerError::InvalidSort(raw.to_owned())),
    };
    if !BUILT_IN_SORTS.contains(&key) && !decl.field(key).is_some_and(|f| f.sortable) {
        return Err(ManagerError::InvalidSort(key.to_owned()));
    }
    Ok((key, dir))
}

/// Appends to each of `plugins` its own `notes`, which are aligned with `plugins`.
fn add_notes(plugins: &mut [LoadedPlugin], notes: Vec<Vec<String>>) {
    for (plugin, extra_notes) in plugins.iter_mut().zip(notes) {
        plugin.notes.extend(extra_notes);
    }
}

impl PluginManager {
    /// Loads every plugin's configuration and sync state, then starts the
    /// scheduler. A resource whose declared fields changed since its values
    /// were stored has them rebuilt and lists again from the beginning. A
    /// plugin whose runtime failed to load, or one of whose stored rows
    /// cannot be decoded, is kept, as `LoadFailed`, and the others start as
    /// usual. Any other store error fails the start. An installed plugin
    /// that declares `[provides.agent]` or `[provides.isolation]` is dropped,
    /// and which agent providers and isolation providers are honoured is
    /// decided here, once ([`Self::agent_providers`],
    /// [`Self::isolation_providers`]), and which plugin holds each git host
    /// ([`Self::host_holder`]).
    pub async fn start(
        store: Store,
        bus: EventBus,
        secrets: Arc<dyn SecretSource>,
        plugins: Vec<LoadedPlugin>,
        cfg: ManagerConfig,
    ) -> Result<PluginManager, ManagerError> {
        let (manager, ()) = Self::launch(store, bus, plugins, cfg, Arc::new(Utc::now), |_, _| {
            (secrets, ())
        })
        .await?;
        Ok(manager)
    }

    /// Atomically constructs [`PluginManager`] and a coupled secret source (such
    /// as [`crate::secrets::SecretsService`]) via [`Arc::new_cyclic`], so the
    /// secret source holds an immutable [`PluginsView`] before any task starts.
    pub async fn start_with_secrets<S>(
        store: Store,
        bus: EventBus,
        plugins: Vec<LoadedPlugin>,
        cfg: ManagerConfig,
        make_secrets: impl FnOnce(PluginsView, &[LoadedPlugin]) -> (Arc<dyn SecretSource>, S),
    ) -> Result<(PluginManager, S), ManagerError> {
        Self::launch(store, bus, plugins, cfg, Arc::new(Utc::now), make_secrets).await
    }

    /// [`Self::start`] with a wall clock of the test's choosing.
    #[cfg(feature = "test-util")]
    pub async fn start_with_clock(
        store: Store,
        bus: EventBus,
        secrets: Arc<dyn SecretSource>,
        plugins: Vec<LoadedPlugin>,
        cfg: ManagerConfig,
        clock: WallClock,
    ) -> Result<PluginManager, ManagerError> {
        let (manager, ()) =
            Self::launch(store, bus, plugins, cfg, clock, |_, _| (secrets, ())).await?;
        Ok(manager)
    }

    async fn launch<S>(
        store: Store,
        bus: EventBus,
        plugins: Vec<LoadedPlugin>,
        cfg: ManagerConfig,
        clock: WallClock,
        make_secrets: impl FnOnce(PluginsView, &[LoadedPlugin]) -> (Arc<dyn SecretSource>, S),
    ) -> Result<(PluginManager, S), ManagerError> {
        let mut ids = HashSet::new();
        let mut plugins: Vec<LoadedPlugin> = plugins
            .into_iter()
            .filter(|plugin| {
                let first = ids.insert(plugin.manifest.id().to_string());
                if !first {
                    tracing::warn!(plugin = %plugin.manifest.id(), "a plugin id is listed twice; the first is kept");
                }
                first
            })
            // As discovery refuses it, should a list bypass discovery.
            .filter(|plugin| {
                let refused =
                    plugin.origin == Origin::Installed && plugin.manifest.provides().agent.is_some();
                if refused {
                    tracing::warn!(plugin = %plugin.manifest.id(), reason = %agents::INSTALLED_AGENT_PROVIDER, "plugin rejected");
                }
                !refused
            })
            // The same for a plugin that provides a sandbox.
            .filter(|plugin| {
                let refused = plugin.origin == Origin::Installed
                    && plugin.manifest.provides().isolation.is_some();
                if refused {
                    tracing::warn!(plugin = %plugin.manifest.id(), reason = %isolation::INSTALLED_ISOLATION_PROVIDER, "plugin rejected");
                }
                !refused
            })
            .collect();
        let (agents, sentences) = agents::honour(&plugins);
        add_notes(&mut plugins, sentences);
        let (isolation, sentences) = isolation::honour(&plugins, &cfg.isolation_adapters);
        add_notes(&mut plugins, sentences);
        let (hosts, sentences) = hosts::decide(&plugins);
        add_notes(&mut plugins, sentences);
        let prepared = prepare_all(&store, &clock, &plugins).await?;
        let action_ids: Vec<String> = plugins
            .iter()
            .map(|plugin| plugin.manifest.id().to_string())
            .collect();
        let commands = match (cfg.commands.mise_home(), &cfg.home) {
            (None, Some(home)) => cfg.commands.with_mise_home(home.clone()),
            _ => cfg.commands,
        };
        let actions = actions::ActionsState::new(action_ids.iter(), cfg.home);
        let (active, _) = watch::channel(0);
        let mut built_extra = None;
        let inner = Arc::new_cyclic(|weak| {
            let view = PluginsView(weak.clone());
            let (secrets, extra) = make_secrets(view, &plugins);
            built_extra = Some(extra);
            let mut managed = BTreeMap::new();
            for (plugin, (prep, effective)) in plugins.into_iter().zip(prepared) {
                let id = plugin.manifest.id().to_string();
                let m = build_managed(plugin, prep, effective, &secrets, &cfg.http, &clock);
                managed.insert(id, m);
            }
            Inner {
                store,
                bus,
                secrets,
                clock,
                pages_per_run: cfg.pages_per_run.max(1),
                backoff_min: cfg.backoff_min,
                backoff_max: cfg.backoff_max,
                plugins: managed,
                permits: Arc::new(Semaphore::new(cfg.max_concurrent.max(1))),
                max_concurrent_per_plugin: cfg.max_concurrent_per_plugin.max(1),
                wake: Arc::new(Notify::new()),
                active,
                commands,
                installing: AtomicBool::new(false),
                next_token: AtomicU64::new(1),
                stopping: AtomicBool::new(false),
                scheduler: Mutex::new(None),
                agents,
                isolation,
                hosts,
                actions,
                mise: cfg.mise,
            }
        });
        // Nothing else can change a run yet: the scheduler and the sweep's
        // task start below, and no route has the manager before this
        // returns. What the last daemon left in flight is ended, what
        // awaited a decision for 24 hours is cancelled, and only then does
        // each open run hold its record again, as before the restart.
        actions::life::start(&inner).await?;
        let task = tokio::spawn(schedule::scheduler(
            Arc::downgrade(&inner),
            Arc::clone(&inner.wake),
        ));
        *inner
            .scheduler
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(task);
        actions::life::start_sweeping(&inner);
        let extra = built_extra.ok_or(ManagerError::Disabled)?;
        Ok((PluginManager { inner }, extra))
    }

    /// Every plugin, sorted by id. Their statuses are read together, so the
    /// version checks of several commands (each agent program's among them)
    /// take about as long as the slowest, not their sum. A status read holds
    /// no lock of the manager's across an `.await`.
    pub async fn list(&self) -> Vec<PluginStatus> {
        futures::future::join_all(
            self.inner
                .plugins
                .values()
                .map(|plugin| status::status(&self.inner, plugin)),
        )
        .await
    }

    pub async fn get(&self, id: &str) -> Option<PluginStatus> {
        let plugin = self.inner.plugins.get(id)?;
        Some(status::status(&self.inner, plugin).await)
    }

    /// The tools of every enabled plugin, in the rail's order: plugins by
    /// name compared without case, then by id; each plugin's tools in its
    /// manifest's order, each with the plugin's state.
    pub async fn tools(&self) -> Vec<ToolInfo> {
        let mut plugins: Vec<&Managed> = self
            .inner
            .plugins
            .values()
            .filter(|plugin| plugin.live().enabled)
            .collect();
        plugins.sort_by_cached_key(|plugin| {
            (plugin.manifest.name().to_lowercase(), plugin.id.clone())
        });
        futures::future::join_all(
            plugins
                .into_iter()
                .map(|plugin| status::tools(&self.inner, plugin)),
        )
        .await
        .into_iter()
        .flatten()
        .collect()
    }

    /// Everything that can be composed: every enabled plugin, sorted by id,
    /// with its resources and their fields and its views; and the
    /// vocabulary.
    pub async fn catalog(&self) -> Catalog {
        let statuses = futures::future::join_all(
            self.inner
                .plugins
                .values()
                .filter(|plugin| plugin.live().enabled)
                .map(|plugin| status::status(&self.inner, plugin)),
        )
        .await;
        let plugins = statuses
            .into_iter()
            .map(|status| CatalogPlugin {
                id: status.id,
                name: status.name,
                state: status.state,
                resources: status.resources,
                views: status.views,
                actions: status.actions,
            })
            .collect();
        Catalog {
            filter_grammar: FILTER_GRAMMAR,
            plugins,
            vocabulary: status::vocabulary(),
            monitors: Vec::new(),
        }
    }

    /// The icon file the plugin `id` (`tool` `None`) or its tool `tool`
    /// shows, which is the one its status names: a tool that names no icon,
    /// or whose file was refused, shows the plugin's. `UnknownTool` for a
    /// tool the plugin does not declare; `NoIconFile` when what it shows is
    /// a catalog name or no icon at all.
    pub fn icon(&self, id: &str, tool: Option<&str>) -> Result<LoadedIcon, ManagerError> {
        let plugin = self.inner.plugin(id)?;
        let tool = match tool {
            None => None,
            Some(tool) => Some(
                plugin
                    .manifest
                    .tools()
                    .iter()
                    .find(|t| t.id == tool)
                    .ok_or(ManagerError::UnknownTool)?,
            ),
        };
        match plugin.shown_icon(tool) {
            Some(ShownIcon::File(icon)) => Ok(icon.clone()),
            Some(ShownIcon::Name(_)) | None => Err(ManagerError::NoIconFile),
        }
    }

    /// Enabling also clears auth and settings problems and failures, drops
    /// the plugin's cached secret values, and makes every resource due now.
    /// Disabling lets a call in flight finish and stops its run before the
    /// next page. For a plugin whose stored state could not be read,
    /// enabling replaces its rows with fresh ones (the manifest's default
    /// settings) and disabling changes nothing.
    pub async fn set_enabled(&self, id: &str, enabled: bool) -> Result<PluginStatus, ManagerError> {
        let inner = &self.inner;
        let plugin = inner.plugin(id)?;
        {
            let _config = plugin.config_writes.lock().await;
            if plugin.is_unreadable() {
                // Disabled already; nothing is written over the unread rows.
                if enabled {
                    let settings = settings::defaults(&plugin.manifest);
                    inner
                        .repair(plugin, PluginConfig { enabled, settings })
                        .await?;
                }
            } else {
                let settings = plugin.live().settings.clone();
                inner
                    .store
                    .set_plugin_config(id, &PluginConfig { enabled, settings })
                    .await?;
                let mut live = plugin.live();
                live.enabled = enabled;
                if enabled {
                    live.reset(Instant::now(), inner.now());
                }
            }
        }
        if enabled {
            inner.secrets.forget(plugin.manifest.id());
            inner.persist_all(plugin).await;
        }
        inner.wake.notify_one();
        Ok(inner.publish_status(plugin).await)
    }

    /// The settings as stored, without defaults.
    pub async fn settings(&self, id: &str) -> Result<Value, ManagerError> {
        Ok(self.inner.plugin(id)?.live().settings.clone())
    }

    /// This daemon's overrides of plugin `id`, as stored, whole; a sentence
    /// for each entry not applied now, and for each applied entry that works
    /// only in part. Reads no database: it answers what the start (or the
    /// last change) loaded.
    ///
    /// # Errors
    ///
    /// `UnknownPlugin` for an id the manager does not hold.
    pub fn vocabulary(&self, id: &str) -> Result<PluginVocabulary, ManagerError> {
        let effective = self.inner.plugin(id)?.effective();
        Ok(PluginVocabulary {
            overrides: effective.overrides.clone(),
            not_honoured: effective.not_honoured.clone(),
            notes: effective.notes.clone(),
        })
    }

    /// Stores `value` if it validates against the manifest; then as enabling.
    /// A run in flight stops before its next page and runs again at once.
    /// For a plugin whose stored state could not be read, its rows are
    /// replaced with fresh ones holding `value`, enabled as a newly found
    /// plugin of its origin would be.
    pub async fn set_settings(&self, id: &str, value: Value) -> Result<PluginStatus, ManagerError> {
        let inner = &self.inner;
        let plugin = inner.plugin(id)?;
        let effective =
            settings::effective(&plugin.manifest, &value).map_err(ManagerError::InvalidSettings)?;
        {
            let _config = plugin.config_writes.lock().await;
            if plugin.is_unreadable() {
                let config = PluginConfig {
                    enabled: plugin.origin == Origin::Builtin,
                    settings: value,
                };
                inner.repair(plugin, config).await?;
            } else {
                let enabled = plugin.live().enabled;
                let config = PluginConfig {
                    enabled,
                    settings: value.clone(),
                };
                inner.store.set_plugin_config(id, &config).await?;
                let mut live = plugin.live();
                if let Ok(loaded) = &plugin.loaded {
                    loaded.services.set_hosts_from_settings(&effective);
                }
                live.settings = value;
                live.settings_error = None;
                live.reset(Instant::now(), inner.now());
            }
        }
        inner.secrets.forget(plugin.manifest.id());
        inner.persist_all(plugin).await;
        inner.wake.notify_one();
        Ok(inner.publish_status(plugin).await)
    }

    /// Queues a run of `resource`, even while the plugin needs auth or
    /// setup; the run checks the plugin's commands again and resolves its
    /// secrets anew (a fresh sign-in counts at once). `Busy` while that
    /// resource syncs; a run of another resource of the plugin finishes
    /// first. Refused while the plugin needs settings (with the reason), and
    /// when it is disabled, cannot run, or the manager is shut down.
    pub async fn sync_now(&self, id: &str, resource: &str) -> Result<(), ManagerError> {
        let plugin = self.inner.plugin(id)?;
        {
            let mut live = plugin.live();
            let Some(running) = live.resource(resource).map(|r| r.running.is_some()) else {
                return Err(ManagerError::UnknownResource);
            };
            if !plugin.can_run() || !live.enabled || self.inner.stopping.load(Ordering::SeqCst) {
                return Err(ManagerError::Disabled);
            }
            if let Some(message) = live.settings_problem() {
                return Err(ManagerError::InvalidSettings(message.to_string()));
            }
            if running {
                return Err(ManagerError::Busy);
            }
            if let Some(r) = live.resource_mut(resource) {
                r.forced = true;
            }
            live.command_checks.forget();
        }
        self.inner.secrets.forget(plugin.manifest.id());
        self.inner.wake.notify_one();
        Ok(())
    }

    /// Installs one of a built-in plugin's commands with `mise use --global`,
    /// then checks the plugin's commands again; when none is missing any more
    /// the plugin is renewed as by enabling. Asking is the approval: nothing
    /// is installed otherwise. One install at a time in the whole daemon
    /// (`mise use --global` edits one global file). Refused for an installed
    /// plugin. When no mise is found, the manager's installer
    /// ([`ManagerConfig::mise`]) installs it first. Answers the plugin's
    /// status after the install and what the install installed, in order
    /// (mise, Node.js, the command): whether
    /// the command itself now runs is the status's state. The install did
    /// not make the command usable when that state is `needs_setup` and
    /// names the command; any other state that is not `ready` (such as a
    /// plugin that is turned off, or one that waits for a sign-in or a
    /// setting) says why the plugin does not run although the command was
    /// installed.
    pub async fn install_command(
        &self,
        id: &str,
        command: &str,
    ) -> Result<smithagents_core::plugin::InstallAnswer, ManagerError> {
        let plugin = self.inner.plugin(id)?;
        let installed = commands::install(&self.inner, plugin, command).await?;
        let plugin = self.inner.publish_status(plugin).await;
        Ok(smithagents_core::plugin::InstallAnswer { plugin, installed })
    }

    /// The plan of installing the built-in plugin `id`'s command `command`:
    /// `UnknownPlugin`, `NotAllowed`, `UnknownCommand` as `install_command`
    /// refuses, then the finder's refusals as `ManagerError::Install`. Takes no
    /// install lock; each item's `name` cleaned as a label is. Under
    /// SMITHAGENTS_NO_MISE_INSTALL=1 the refusal is the install's,
    /// `MiseTakenAway`, before `node` is looked up.
    pub async fn install_plan(
        &self,
        id: &str,
        command: &str,
    ) -> Result<smithagents_core::plugin::InstallPlan, ManagerError> {
        let plugin = self.inner.plugin(id)?;
        commands::plan(&self.inner, plugin, command).await
    }

    /// Whether an install runs now (the manager's `installing` flag): the
    /// daemon's idle monitor counts it as activity.
    pub fn installing(&self) -> bool {
        self.inner.installing.load(Ordering::SeqCst)
    }

    /// A fresh check of the command `command` that the built-in plugin `id`
    /// declares (the status's cached check is neither read nor replaced).
    /// Refused for an installed plugin (`NotAllowed`), a command the plugin
    /// does not declare (`UnknownCommand`), and, as [`Self::run_command`] is,
    /// while the plugin is disabled or cannot run (`Disabled`): a command that
    /// may not run is not reported ready. The command an agent provider's
    /// binding names is checked with what every check of it is given (the
    /// binding's `fixed_env`, and the Codex provider's `CODEX_HOME`, a
    /// folder nothing can write); the state is answered as found,
    /// `UnknownVersion` included. The command an isolation provider's binding
    /// names is never run: it is `UnknownVersion` with its path when found,
    /// else missing (the sandbox service checks it, with the tool's own
    /// environment).
    pub async fn command_state(
        &self,
        id: &str,
        command: &str,
    ) -> Result<CommandState, ManagerError> {
        let plugin = self.inner.plugin(id)?;
        let decl = commands::builtin_command(plugin, command)?;
        self.inner.commands_usable(plugin)?;
        commands::note_lookup(&self.inner, plugin, decl);
        Ok(commands::state_of(&self.inner, &plugin.manifest, decl).await)
    }

    /// Runs the command `command` that the built-in plugin `id` declares, for
    /// the daemon's own code: `<command> <args>` in `run.cwd`, found and run as
    /// every command is (no shell, no `SMITHAGENTS_*` variable, a timeout, at
    /// most 64 KiB of output), with the secrets its declaration's `env` names
    /// as variables, all resolved before it starts. The answer is the first
    /// line it printed, given to the caller only: the manager neither logs nor
    /// keeps it. The same refusals as [`Self::command_state`]: disabling the
    /// plugin is the user's off switch for its commands. A secret that does
    /// not resolve is `ManagerError::CommandSecret`, and nothing is started. A
    /// run that fails is `ManagerError::Command`, which carries nothing the
    /// command printed.
    pub async fn run_command(
        &self,
        id: &str,
        command: &str,
        run: CommandRun<'_>,
    ) -> Result<Option<String>, ManagerError> {
        let (decl, secrets) = self.command_secrets(id, command).await?;
        self.inner
            .commands
            .run_with_secrets(&decl.name, run, &secrets)
            .await
            .map_err(ManagerError::Command)
    }

    /// [`Self::run_command`] for the command's exit status alone, with its
    /// refusals and its `env` secrets: neither its standard output nor its
    /// standard error is read (both go to `/dev/null`). `Ok` when it exits 0;
    /// a non-zero exit is `ManagerError::Command(CommandRunError::Failed)`,
    /// and running past `run.timeout` is
    /// `ManagerError::Command(CommandRunError::Timeout)`.
    pub async fn run_command_status(
        &self,
        id: &str,
        command: &str,
        run: CommandRun<'_>,
    ) -> Result<(), ManagerError> {
        let (decl, secrets) = self.command_secrets(id, command).await?;
        self.inner
            .commands
            .run_status(&decl.name, run, &secrets)
            .await
            .map_err(ManagerError::Command)
    }

    /// The declaration of the built-in plugin `id`'s command `command`, and
    /// the secrets its `env` names, resolved through the manager's source in
    /// the map's order. Refused, before anything is resolved, as
    /// [`Self::command_state`] is. The first secret that does not resolve is
    /// `CommandSecret` with its key and sentence (the source has logged it
    /// with what a log may say of it; the manager logs only the plugin, the
    /// command and the key). Resolving may take a while (a provider can ask
    /// its owner to unlock a vault), so the plugin is asked again afterwards,
    /// whether its secrets resolved or not: one turned off meanwhile runs
    /// nothing and is `Disabled`. No lock of the manager is held while the
    /// source resolves.
    async fn command_secrets(
        &self,
        id: &str,
        command: &str,
    ) -> Result<(&CommandDecl, Vec<(String, Secret)>), ManagerError> {
        let plugin = self.inner.plugin(id)?;
        let decl = commands::builtin_command(plugin, command)?;
        self.inner.commands_usable(plugin)?;
        let secrets = match self
            .inner
            .secrets
            .command_env(plugin.manifest.id(), decl)
            .await
        {
            Ok(secrets) => secrets,
            Err((key, Unresolved(sentence))) => {
                // A plugin turned off meanwhile is off, whatever its secret.
                self.inner.commands_usable(plugin)?;
                tracing::debug!(
                    plugin = %plugin.id,
                    command = %decl.name,
                    key = %key,
                    "a secret the command needs did not resolve; it was not run"
                );
                return Err(ManagerError::CommandSecret {
                    key,
                    sentence: clean_message(&sentence),
                });
            }
        };
        self.inner.commands_usable(plugin)?;
        Ok((decl, secrets))
    }

    /// A view of this manager for the secrets service, which never keeps it
    /// alive: see [`PluginsView`].
    pub fn view(&self) -> PluginsView {
        PluginsView(Arc::downgrade(&self.inner))
    }

    /// One page of a resource's items, as `req` asks. The request is checked
    /// against the resource's declared fields before the store sees it: a
    /// sort they do not allow is `InvalidSort`, and a filter, or a parent on
    /// a resource without a parent field, is `InvalidFilter`. A request that
    /// passes these checks and that the store refuses all the same
    /// ([`StoreError::BadQuery`]) shows the checks and the store disagree,
    /// a fault of the daemon, not of the request: it is logged and returned
    /// as `ManagerError::Store`.
    pub async fn items(
        &self,
        id: &str,
        resource: &str,
        req: ItemsRequest,
    ) -> Result<ItemsPage, ManagerError> {
        let plugin = self.inner.plugin(id)?;
        let effective = plugin.effective();
        let decl = effective
            .manifest
            .resource(resource)
            .ok_or(ManagerError::UnknownResource)?;
        let default = SortDecl::default();
        let sort = match req.sort.as_deref() {
            Some(raw) => parse_sort(decl, raw)?,
            None => (default.by.as_str(), default.dir),
        };
        let filter = req
            .filter
            .as_ref()
            .map(|raw| Filter::parse(raw, decl))
            .transpose()
            .map_err(ManagerError::InvalidFilter)?;
        if req.parent.is_some() && decl.parent_field().is_none() {
            return Err(ManagerError::InvalidFilter(FilterError::UnknownField(
                PARENT.to_owned(),
            )));
        }
        let query = ItemsQuery {
            limit: req.limit,
            after: req.after.as_deref(),
            q: req.q.as_deref(),
            sort,
            filter: filter.as_ref(),
            parent: req.parent.as_deref(),
        };
        let page = self
            .inner
            .store
            .list_items(id, decl, &query, self.inner.now())
            .await;
        if let Err(StoreError::BadQuery(reason)) = &page {
            // The reason quotes nothing from the request.
            tracing::error!(plugin = %id, resource, "the store refused a listing its checks allowed: {reason}");
        }
        Ok(page?)
    }

    /// The distinct values of a filterable text, enum, tags, link or ref
    /// field, for a filter's menu: at most 200, and whether there are more.
    /// An undeclared field is `InvalidFilter(UnknownField)`; one that is not
    /// filterable, is of another type, or is a member every item has, is
    /// `InvalidFilter(NotFilterable)`.
    pub async fn values(
        &self,
        id: &str,
        resource: &str,
        field: &str,
    ) -> Result<(Vec<String>, bool), ManagerError> {
        let plugin = self.inner.plugin(id)?;
        let effective = plugin.effective();
        let decl = effective
            .manifest
            .resource(resource)
            .ok_or(ManagerError::UnknownResource)?;
        let refused =
            |e: fn(String) -> FilterError| ManagerError::InvalidFilter(e(field.to_owned()));
        let Some(f) = decl.field(field) else {
            return Err(if BUILT_IN_FIELDS.contains(&field) {
                refused(FilterError::NotFilterable)
            } else {
                refused(FilterError::UnknownField)
            });
        };
        let listed = f.filterable
            && matches!(
                f.ty,
                FieldType::Text
                    | FieldType::Enum
                    | FieldType::Tags
                    | FieldType::Link
                    | FieldType::Ref
            );
        if !listed {
            return Err(refused(FilterError::NotFilterable));
        }
        Ok(self
            .inner
            .store
            .distinct_values(id, &decl.kind, &f.key, MAX_VALUES)
            .await?)
    }

    /// What the stored record `item` of `resource` gives an intent (see
    /// [`Ticket`]): `UnknownPlugin`, `UnknownResource`, `NotATicket` when the
    /// resource's shape is not `ticket` (another shape, none, or one this
    /// build does not know), `UnknownRecord` when no stored record of the
    /// resource has exactly that id ([`Store::get_item`]). As a listing
    /// does, it reads what is stored, whatever the plugin's state now.
    pub async fn ticket(
        &self,
        id: &str,
        resource: &str,
        item: &str,
    ) -> Result<Ticket, ManagerError> {
        let plugin = self.inner.plugin(id)?;
        let effective = plugin.effective();
        let decl = effective
            .manifest
            .resource(resource)
            .ok_or(ManagerError::UnknownResource)?;
        if decl.shape.as_deref().and_then(Shape::parse) != Some(Shape::Ticket) {
            return Err(ManagerError::NotATicket);
        }
        let stored = self
            .inner
            .store
            .get_item(id, &decl.kind, item)
            .await
            .map_err(without_text)?
            .ok_or(ManagerError::UnknownRecord)?;
        let role = |role: Role| {
            decl.role_field(role)
                .and_then(|field| stored.fields.get(&field.key))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        Ok(Ticket {
            reference: role(Role::Reference),
            body: role(Role::Body),
            repository: role(Role::Repository),
            title: stored.title,
            url: stored.url,
        })
    }

    /// The values of the `worktree`, `repository` and `branch` roles of the
    /// stored record `item` of `resource`, through this daemon's overrides,
    /// whatever the resource's shape and the plugin's state. A value is kept
    /// only when it is a non-empty string within its bound (a worktree:
    /// absolute and at most [`MAX_WORKTREE_BYTES`]; a repository:
    /// lower-cased, then at most [`MAX_REPOSITORY_BYTES`]; a branch:
    /// [`MAX_BRANCH_BYTES`]).
    ///
    /// # Errors
    ///
    /// `UnknownPlugin`, `UnknownResource`, `UnknownRecord` (no stored record
    /// of the resource has exactly that id) and `Store`.
    pub async fn link_keys(
        &self,
        id: &str,
        resource: &str,
        item: &str,
    ) -> Result<LinkKeys, ManagerError> {
        let plugin = self.inner.plugin(id)?;
        let effective = plugin.effective();
        let decl = effective
            .manifest
            .resource(resource)
            .ok_or(ManagerError::UnknownResource)?;
        let stored = self
            .inner
            .store
            .get_item(id, &decl.kind, item)
            .await
            .map_err(without_text)?
            .ok_or(ManagerError::UnknownRecord)?;
        let role = |role: Role| {
            decl.role_field(role)
                .and_then(|field| stored.fields.get(&field.key))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
        };
        let within = |value: &str, max: usize| (value.len() <= max).then(|| value.to_owned());
        Ok(LinkKeys {
            worktree: role(Role::Worktree)
                .filter(|v| v.starts_with('/'))
                .and_then(|v| within(v, MAX_WORKTREE_BYTES)),
            // Lower-casing can lengthen a string, so the bound applies to the lower-cased one.
            repository: role(Role::Repository)
                .and_then(|v| within(&v.to_lowercase(), MAX_REPOSITORY_BYTES)),
            branch: role(Role::Branch).and_then(|v| within(v, MAX_BRANCH_BYTES)),
        })
    }

    /// Stops scheduling and waits up to 5 s for runs in flight. A call still
    /// running after that is left to finish or time out on its own; its run
    /// fetches no further page.
    ///
    /// The runs of plugin actions: the sweep stops, and those that are
    /// `running` are waited for within the same 5 s. One still running then
    /// is left so in the store, for the next start to fail; one approved
    /// and waiting for a place is not waited for, and is not started.
    pub async fn shutdown(&self) {
        let inner = &self.inner;
        inner.stopping.store(true, Ordering::SeqCst);
        // Runs waiting for a slot give up.
        inner.permits.close();
        inner.wake.notify_one();
        let task = inner
            .scheduler
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(task) = task {
            if let Err(e) = task.await {
                tracing::error!("the plugin scheduler failed: {e}");
            }
        }
        actions::life::stop_sweeping(inner).await;
        // One grace for the syncs and the action runs, waited for together.
        let grace_ends = Instant::now() + SHUTDOWN_GRACE;
        let mut idle = inner.active.subscribe();
        if tokio::time::timeout(SHUTDOWN_GRACE, idle.wait_for(|n| *n == 0))
            .await
            .is_err()
        {
            tracing::warn!("plugin syncs still running after 5 s are left to finish on their own");
        }
        actions::life::wait_for_running(inner, grace_ends).await;
    }

    /// One scheduling pass, awaited until every run it started (and any it
    /// had to wait for) has ended; repeats while a pass starts something.
    /// Returns with no run in flight, including runs the scheduler task
    /// started meanwhile.
    #[cfg(feature = "test-util")]
    pub async fn run_due(&self) {
        let mut idle = self.inner.active.subscribe();
        loop {
            // An error means the manager is gone, which `self` rules out.
            let _ = idle.wait_for(|n| *n == 0).await;
            // The scheduler task may have started a run since the wait saw
            // none: return only when nothing runs after an empty pass.
            if schedule::pass(&self.inner) == 0 && *self.inner.active.borrow() == 0 {
                return;
            }
        }
    }

    /// The agent providers the daemon honours, in load order, whatever each
    /// one's enabled state.
    pub fn agent_providers(&self) -> Vec<AgentProvider> {
        self.inner.agents.clone()
    }

    /// The isolation providers the daemon honours, in load order, whatever
    /// each one's enabled state.
    pub fn isolation_providers(&self) -> Vec<IsolationProvider> {
        self.inner.isolation.clone()
    }

    /// The plugin holding `host` (lower case, as a repository's identity gives it), as decided
    /// when the manager started; `None` when no plugin names it.
    pub fn host_holder(&self, host: &str) -> Option<HostHolder> {
        self.inner.hosts.holder(host).cloned()
    }

    /// Plugin `id`'s commands as a check of them found them: the held
    /// answer when it is younger than `max_age` (so `Duration::ZERO` takes
    /// none); else the answer of the check of this plugin that runs now,
    /// which it waits for, whatever its age; else a new check's.
    /// `UnknownPlugin`, `NotAllowed` and `Disabled`, as `command_state`
    /// refuses, before anything runs.
    pub async fn checked_commands(
        &self,
        id: &str,
        max_age: Duration,
    ) -> Result<CommandsChecked, ManagerError> {
        let plugin = self.inner.plugin(id)?;
        commands::builtin(plugin)?;
        self.inner.commands_usable(plugin)?;
        Ok(commands::checked(&self.inner, plugin, max_age)
            .await
            .answer())
    }

    /// The held answer, whatever its age; `None` before a check of the
    /// plugin has ended (or after `forget`). Runs nothing, waits for nothing.
    /// `UnknownPlugin` for an id the manager does not hold.
    pub fn held_commands(&self, id: &str) -> Result<Option<CommandsChecked>, ManagerError> {
        let plugin = self.inner.plugin(id)?;
        let held = plugin
            .live()
            .command_checks
            .held()
            .map(commands::CommandCheck::answer);
        Ok(held)
    }

    /// Forgets the held answer of plugin `id`'s commands, as an install
    /// does: a check that is running does not store its answer.
    /// `UnknownPlugin` for an id the manager does not hold.
    pub fn forget_commands(&self, id: &str) -> Result<(), ManagerError> {
        self.inner.plugin(id)?.live().command_checks.forget();
        Ok(())
    }

    /// The finder the manager looks commands up with: its flags and guards.
    pub fn finder(&self) -> &CommandFinder {
        &self.inner.commands
    }

    /// What the monitors read, copied out of memory: every resource of every
    /// plugin (whether the plugin is enabled and can run, when it last synced
    /// well, and whether a listing of it is under way), and every monitor
    /// a manifest declares, whatever the plugin's state. Each plugin's lock is
    /// held only to copy; nothing here waits or reads the database.
    pub fn monitor_inputs(&self) -> (Vec<Watched>, Vec<Declared>) {
        let mut watched = Vec::new();
        let mut declared = Vec::new();
        for plugin in self.inner.plugins.values() {
            let can_run = plugin.can_run();
            let effective = plugin.effective();
            let live = plugin.live();
            for resource in &live.resources {
                let Some(decl) = effective.manifest.resource(&resource.kind) else {
                    continue;
                };
                watched.push(Watched {
                    plugin_id: plugin.id.clone(),
                    interval_secs: decl.interval_secs,
                    decl: decl.clone(),
                    usable: live.enabled && can_run,
                    enabled: live.enabled,
                    last_ok_at: resource.sync.last_ok_at,
                    listing: resource.sync.listing_id.is_some(),
                });
            }
            drop(live);
            declared.extend(plugin.manifest.monitors().iter().map(|decl| Declared {
                plugin_id: plugin.id.clone(),
                decl: decl.clone(),
            }));
        }
        (watched, declared)
    }
}

impl Inner {
    fn plugin(&self, id: &str) -> Result<&Managed, ManagerError> {
        self.plugins.get(id).ok_or(ManagerError::UnknownPlugin)
    }

    /// `Disabled` unless the plugin's commands may be checked or run for the
    /// daemon's code now: as for `sync_now`, it must be loaded and allowed to
    /// run, enabled, not stopped, and the manager not shut down. Installing
    /// a command, which the user asks for, does not ask this.
    fn commands_usable(&self, plugin: &Managed) -> Result<(), ManagerError> {
        let live = plugin.live();
        if !plugin.can_run() || !live.enabled || self.stopping.load(Ordering::SeqCst) {
            return Err(ManagerError::Disabled);
        }
        Ok(())
    }

    /// See [`PluginsView::renew_held`]. Takes the plugin's `config_writes`,
    /// then its `live` (no `.await` under it) to look and reset; then, as
    /// enabling does after them, `sync_writes` and `live` for each resource's
    /// row, and `live` for the status: the order every other path takes them
    /// in, so no two wait on each other. The check and the reset are one hold
    /// of `live`, so a run, a sync, enabling or shutdown sees the plugin
    /// either held or renewed, never between.
    async fn renew_held(&self, plugin: &Managed) -> bool {
        {
            // Serialises the renewal with enabling and new settings, which
            // reset the plugin under it too.
            let _config = plugin.config_writes.lock().await;
            let mut live = plugin.live();
            // Held because a secret did not resolve: a plugin whose own
            // service refused the credentials it was given (`missing` empty)
            // learns nothing from a check that finds its secrets resolving.
            let held = matches!(
                &live.problem,
                Some(Problem::NeedsAuth { missing, .. }) if !missing.is_empty()
            );
            if !held
                || !plugin.can_run()
                || !live.enabled
                || live.settings_error.is_some()
                || self.stopping.load(Ordering::SeqCst)
            {
                return false;
            }
            live.reset(Instant::now(), self.now());
        }
        self.persist_all(plugin).await;
        self.wake.notify_one();
        self.publish_status(plugin).await;
        true
    }

    /// Replaces the rows of a plugin whose stored state could not be read:
    /// its configuration becomes `config` and its sync state is dropped, in
    /// one transaction, so a crash leaves either the old rows (still
    /// unreadable) or the new ones. Its items stay; the next complete
    /// listing reconciles them. The plugin then starts over as if newly
    /// found. The caller holds its `config_writes`.
    async fn repair(&self, plugin: &Managed, config: PluginConfig) -> Result<(), ManagerError> {
        let _writes = plugin.sync_writes.lock().await;
        self.store.reset_plugin_state(&plugin.id, &config).await?;
        tracing::warn!(plugin = %plugin.id, "replaced the plugin's unreadable stored state with a fresh one");
        let mut live = plugin.live();
        let effective = settings::effective(&plugin.manifest, &config.settings);
        if let (Ok(eff), Ok(loaded)) = (&effective, &plugin.loaded) {
            loaded.services.set_hosts_from_settings(eff);
        }
        live.settings_error = effective.err();
        live.enabled = config.enabled;
        live.settings = config.settings;
        for r in &mut live.resources {
            r.sync = SyncState::default();
        }
        live.reset(Instant::now(), self.now());
        plugin.unreadable_state.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    /// The first retry delay after `failures` failures in a row.
    fn backoff(&self, failures: u32) -> Duration {
        let factor = 2u32.saturating_pow(failures.saturating_sub(1));
        self.backoff_min
            .saturating_mul(factor)
            .min(self.backoff_max)
    }

    /// Writes the resource's sync state as it is now; never over rows that
    /// could not be read.
    async fn persist(&self, plugin: &Managed, kind: &str) {
        if plugin.is_unreadable() {
            return;
        }
        let _writes = plugin.sync_writes.lock().await;
        let Some(state) = plugin.live().resource(kind).map(|r| r.sync.clone()) else {
            return;
        };
        if let Err(e) = self.store.save_sync_state(&plugin.id, kind, &state).await {
            tracing::error!(plugin = %plugin.id, resource = %kind, "cannot save the sync state: {e}");
        }
    }

    async fn persist_all(&self, plugin: &Managed) {
        for decl in plugin.manifest.resources() {
            self.persist(plugin, &decl.kind).await;
        }
    }

    async fn publish_status(&self, plugin: &Managed) -> PluginStatus {
        let status = status::status(self, plugin).await;
        self.bus
            .publish(EventKind::PluginUpdated(status.clone().for_event()));
        status
    }

    /// Asks for a sync of `kind`, a resource `plugin` declares (any other
    /// kind is left), and wakes the scheduler: it runs next, as `sync_now`'s
    /// does, and while it syncs already, again once that sync ends. It
    /// forgets nothing, so it asks only where `sync_now` would sync without
    /// forgetting anything: a plugin that can run, enabled, not held for
    /// sign-in, settings or setup, nor stopped, and the manager not shutting
    /// down. A held plugin shows the change at its next sync, its own or
    /// the owner's.
    fn request_sync(&self, plugin: &Managed, kind: &str) {
        {
            let mut live = plugin.live();
            let held = schedule::held(&live);
            if !plugin.can_run() || !live.enabled || held || self.stopping.load(Ordering::SeqCst) {
                return;
            }
            if let Some(r) = live.resource_mut(kind) {
                r.forced = true;
            }
        }
        self.wake.notify_one();
    }
}

/// What the store holds for one plugin at start.
struct Stored {
    config: PluginConfig,
    /// In manifest order.
    syncs: Vec<SyncState>,
}

/// Creates the plugin's configuration if absent, drops the stored resources
/// its manifest no longer declares, reads the rest, and then brings each
/// one's stored values in line with its declared fields
/// ([`apply_declaration`]), the time `now` being when it is due. `manifest` is
/// the plugin's own, which says what it still declares; `effective` is it with
/// this daemon's overrides applied, which says what its values index.
async fn read_stored(
    store: &Store,
    id: &str,
    manifest: &Manifest,
    effective: &Manifest,
    origin: Origin,
    now: DateTime<Utc>,
) -> Result<Stored, StoreError> {
    let config = match store.plugin_config(id).await? {
        Some(config) => config,
        None => {
            let config = PluginConfig {
                enabled: origin == Origin::Builtin,
                settings: settings::defaults(manifest),
            };
            store.set_plugin_config(id, &config).await?;
            config
        }
    };
    for kind in store.known_resources(id).await? {
        if !manifest.resources().iter().any(|r| r.kind == kind) {
            let removed = store.delete_resource(id, &kind).await?;
            tracing::info!(plugin = %id, resource = %kind, removed, "removed a resource the plugin no longer declares");
        }
    }
    let mut syncs = Vec::with_capacity(manifest.resources().len());
    for decl in manifest.resources() {
        syncs.push(store.sync_state(id, &decl.kind).await?);
    }
    // Only once every row was read: nothing is written for a plugin one of
    // whose rows cannot be.
    for (declared, sync) in manifest.resources().iter().zip(&mut syncs) {
        let decl = effective.resource(&declared.kind).unwrap_or(declared);
        apply_declaration(store, id, declared, decl, sync, now).await?;
    }
    Ok(Stored { config, syncs })
}

/// What a resource's values index is its stored schema
/// ([`stored_schema`]): the fields `declared` (the plugin's own) indexes,
/// then those `effective` (with this daemon's overrides) adds. When they are
/// not what its stored values were kept for (none counts as no fields),
/// rebuilds the values from the stored items under `effective`, and then:
///
/// - when the plugin's own part differs, restarts the listing, which records
///   the new schema and makes the resource due at `now`;
/// - when only the overrides' part differs, records the new schema and keeps
///   the cursor and the listing: nothing is listed again for a person's
///   change.
///
/// `sync` is read again (or its schema set), so that no later save of it puts
/// the old state back. A rebuild that fails is logged and changes nothing
/// else. The stored schema of a change of overrides is marked unfinished
/// ([`vocabulary::mark_unfinished`]) BEFORE the rebuild, as batches are
/// committed one at a time, and stays so until the new schema is recorded: a
/// failure leaves it for the next start, or a `PUT`, to rebuild again; when the
/// mark cannot be written nothing is rebuilt, and `sync` holds the mark in
/// memory for a `PUT` of this run. This runs before the scheduler
/// starts, so no run of the resource writes values meanwhile.
async fn apply_declaration(
    store: &Store,
    id: &str,
    declared: &ResourceDecl,
    effective: &ResourceDecl,
    sync: &mut SyncState,
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    let wanted = stored_schema(declared, effective);
    let stored = sync.schema.as_deref().unwrap_or_default();
    if stored == wanted {
        return Ok(());
    }
    let relist = split_schema(stored).0 != declared.fingerprint();
    let kind = &declared.kind;
    if !relist {
        // The rebuild commits batches under the new overrides: the stored
        // schema reads "unfinished" until `record_schema(wanted)` below. When
        // the mark cannot be written, nothing is rebuilt.
        match vocabulary::mark_unfinished(store, id, declared).await {
            Ok(marked) => sync.schema = Some(marked),
            Err(e) => {
                // Kept in memory: the plugin runs on the new overrides, so a
                // `PUT` back to the stored set must rebuild.
                sync.schema = Some(vocabulary::unfinished_mark(declared));
                let shown = (!is_unreadable_row(&e)).then_some(&e);
                log_unrebuilt(id, kind, false, shown);
                return Ok(());
            }
        }
    }
    match store.rebuild_values(id, effective).await {
        Ok(items) if relist => {
            store.restart_listing(id, kind, &wanted, now).await?;
            *sync = store.sync_state(id, kind).await?;
            tracing::info!(plugin = %id, resource = %kind, items, "the resource's declared fields changed: rebuilt its values and restarted its listing");
        }
        Ok(items) => {
            store.record_schema(id, kind, &wanted).await?;
            sync.schema = Some(wanted);
            tracing::info!(plugin = %id, resource = %kind, items, "the fields this daemon's overrides index changed: rebuilt the resource's values and kept its listing");
        }
        Err(e) => {
            // The error may quote what an item holds.
            let shown = (!is_unreadable_row(&e)).then_some(&e);
            // Under a change of overrides the mark is already stored.
            log_unrebuilt(id, kind, relist, shown);
        }
    }
    Ok(())
}

/// The log line of a rebuild of `kind`'s values that failed, with the
/// error's text only when it is not an unreadable row (which may quote what
/// an item holds). `relist`: it was the plugin's own fields that changed;
/// else a change of this daemon's overrides.
fn log_unrebuilt(id: &str, kind: &str, relist: bool, error: Option<&StoreError>) {
    match (relist, error) {
        (true, None) => {
            tracing::error!(plugin = %id, resource = %kind, "cannot rebuild the values of the resource's declared fields, as a stored item cannot be read; the next start tries again");
        }
        (true, Some(e)) => {
            tracing::error!(plugin = %id, resource = %kind, "cannot rebuild the values of the resource's declared fields; the next start tries again: {e}");
        }
        (false, None) => {
            tracing::error!(plugin = %id, resource = %kind, "cannot rebuild the values of the resource after its overrides changed, as a stored item cannot be read; the next start tries again");
        }
        (false, Some(e)) => {
            tracing::error!(plugin = %id, resource = %kind, "cannot rebuild the values of the resource after its overrides changed; the next start tries again: {e}");
        }
    }
}

/// `error` as a route may log it: one that is an unreadable stored row says so
/// in a fixed sentence, as serde's and the database's text can quote what the
/// row holds (a stranger's text). The answer is the same.
fn without_text(error: StoreError) -> ManagerError {
    if is_unreadable_row(&error) {
        ManagerError::Store(StoreError::Corrupt(
            "a stored record cannot be read".to_owned(),
        ))
    } else {
        ManagerError::Store(error)
    }
}

/// A value in one of the plugin's own rows that cannot be decoded, as
/// opposed to a database that cannot be used.
fn is_unreadable_row(e: &StoreError) -> bool {
    matches!(
        e,
        StoreError::Corrupt(_)
            | StoreError::Sqlx(sqlx::Error::ColumnDecode { .. } | sqlx::Error::Decode(_))
    )
}

struct PreparedStored {
    stored: Stored,
    unreadable_state: bool,
}

/// Reads every plugin's stored rows, each with the overrides this daemon
/// keeps for it ([`vocabulary::load`]), in the plugins' order.
async fn prepare_all(
    store: &Store,
    clock: &WallClock,
    plugins: &[LoadedPlugin],
) -> Result<Vec<(PreparedStored, Effective)>, ManagerError> {
    let mut prepared = Vec::with_capacity(plugins.len());
    for plugin in plugins {
        let id = plugin.manifest.id().to_string();
        let id = id.as_str();
        let effective = vocabulary::load(store, id, &plugin.manifest).await;
        let prep = prepare_stored(
            store,
            clock,
            id,
            &plugin.manifest,
            &effective.manifest,
            plugin.origin,
        )
        .await?;
        prepared.push((prep, effective));
    }
    Ok(prepared)
}

/// Reads one plugin's stored rows. A row that cannot be decoded leaves the
/// plugin `LoadFailed` (see [`Managed::unreadable_state`]); any other store
/// error fails the start. `effective` is the plugin's own `manifest` with this
/// daemon's overrides applied.
async fn prepare_stored(
    store: &Store,
    clock: &WallClock,
    id: &str,
    manifest: &Manifest,
    effective: &Manifest,
    origin: Origin,
) -> Result<PreparedStored, ManagerError> {
    let (stored, unreadable_state) = match read_stored(
        store,
        id,
        manifest,
        effective,
        origin,
        clock(),
    )
    .await
    {
        Ok(stored) => (stored, false),
        Err(e) if is_unreadable_row(&e) => {
            // The error may quote what the row holds: the id only.
            tracing::error!(plugin = %id, "{UNREADABLE_STATE}; the plugin is not loaded until it is enabled or given settings");
            let stored = Stored {
                config: PluginConfig {
                    enabled: false,
                    settings: settings::defaults(manifest),
                },
                syncs: vec![SyncState::default(); manifest.resources().len()],
            };
            (stored, true)
        }
        Err(e) => return Err(e.into()),
    };
    Ok(PreparedStored {
        stored,
        unreadable_state,
    })
}

/// Builds one plugin's in-memory state synchronously inside [`Arc::new_cyclic`].
fn build_managed(
    plugin: LoadedPlugin,
    prep: PreparedStored,
    effective: Effective,
    secrets: &Arc<dyn SecretSource>,
    http: &HttpPolicy,
    clock: &WallClock,
) -> Managed {
    let LoadedPlugin {
        manifest,
        origin,
        backend,
        icons,
        notes,
    } = plugin;
    let id = manifest.id().to_string();
    let PreparedStored {
        stored,
        unreadable_state,
    } = prep;
    let Stored { config, syncs } = stored;
    let loaded = match backend {
        Err(message) => Err(clean_message(&message)),
        // Only a built-in plugin's command is run: one handed over from
        // elsewhere never has one run, whatever its manifest says.
        Ok(_) if manifest.host() == HostMode::Command && origin != Origin::Builtin => {
            Err("an installed plugin's commands are not run".to_owned())
        }
        Ok(backend) => match HostServices::new(&manifest, Arc::clone(secrets), http.clone()) {
            Ok(services) => {
                if !manifest.hosts_from_settings().is_empty() {
                    if let Ok(eff) = settings::effective(&manifest, &config.settings) {
                        services.set_hosts_from_settings(&eff);
                    }
                }
                Ok(Loaded {
                    backend,
                    services: Arc::new(services),
                })
            }
            Err(e) => Err(services_failure(&e).to_string()),
        },
    };
    let (now, wall) = (Instant::now(), clock());
    let resources = manifest
        .resources()
        .iter()
        .zip(syncs)
        .map(|(decl, sync)| ResourceLive {
            kind: decl.kind.clone(),
            interval: Duration::from_secs(decl.interval_secs.into()),
            due: due_from(sync.next_due_at, now, wall),
            forced: false,
            running: None,
            listing_generation: 0,
            sync,
        })
        .collect();
    let settings_error = settings::effective(&manifest, &config.settings).err();
    let unapproved_commands = match origin {
        Origin::Builtin => false,
        Origin::Installed => !manifest.commands().is_empty(),
    };
    // A note about a word the host does not know quotes the manifest, at
    // any length.
    let not_honoured = manifest
        .notes()
        .iter()
        .map(|note| clean_message(&note.to_string()))
        .chain(notes.iter().map(|note| clean_message(note)))
        .collect();
    Managed {
        id,
        origin,
        loaded,
        icons,
        not_honoured,
        unreadable_state: AtomicBool::new(unreadable_state),
        unapproved_commands,
        live: Mutex::new(Live {
            enabled: config.enabled,
            settings: config.settings,
            settings_error,
            problem: None,
            generation: 0,
            resources,
            command_checks: commands::CommandChecks::default(),
        }),
        vocabulary: Mutex::new(Arc::new(effective)),
        config_writes: tokio::sync::Mutex::new(()),
        sync_writes: tokio::sync::Mutex::new(()),
        looked_up: AtomicBool::new(false),
        manifest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn stored_due_times_map_onto_the_scheduling_clock() {
        let now = Instant::now();
        let wall: DateTime<Utc> = "2026-11-26T10:00:00Z".parse().unwrap();
        assert_eq!(due_from(None, now, wall), now);
        assert_eq!(due_from(Some(wall - TimeDelta::hours(1)), now, wall), now);
        assert_eq!(
            due_from(Some(wall + TimeDelta::seconds(90)), now, wall),
            now + Duration::from_secs(90)
        );
    }

    #[test]
    fn an_error_s_debug_is_the_derived_one_but_hides_a_command_secret_s_sentence() {
        assert_eq!(format!("{:?}", ManagerError::Disabled), "Disabled");
        assert_eq!(
            format!("{:?}", ManagerError::InvalidSettings("bad".into())),
            "InvalidSettings(\"bad\")"
        );
        assert_eq!(
            format!(
                "{:?}",
                ManagerError::Command(CommandRunError::Failed { status: Some(1) })
            ),
            "Command(Failed { status: Some(1) })"
        );
        let e = ManagerError::CommandSecret {
            key: "token".into(),
            sentence: "the variable ghp_unit5ecret000000000000000000 is not set".into(),
        };
        assert_eq!(format!("{e:?}"), "CommandSecret { key: \"token\", .. }");
        assert!(!format!("{e:#?}").contains("5ecret"));
        assert_eq!(e.to_string(), "the command's secret token did not resolve");
    }

    #[test]
    fn delays_are_capped_so_stored_times_stay_readable() {
        let wall: DateTime<Utc> = "2026-11-26T10:00:00Z".parse().unwrap();
        let far = wall_after(wall, Duration::MAX);
        assert_eq!(far, wall_after(wall, MAX_DELAY));
        assert!(far > wall + TimeDelta::days(100 * 365));
        // The store writes RFC 3339, which needs a four-digit year.
        let text = far.to_rfc3339();
        assert_eq!(DateTime::parse_from_rfc3339(&text).unwrap(), far, "{text}");
    }

    #[test]
    fn a_run_over_its_bound_is_no_unreadable_row() {
        // A run the store refused to write is a slip of the daemon's, not
        // a stored value that cannot be decoded: no plugin is left
        // `LoadFailed` for it.
        assert!(!is_unreadable_row(&StoreError::OverBound("error")));
        assert!(is_unreadable_row(&StoreError::Corrupt("bad".into())));
    }
}
