//! The secrets service: the one reader and writer of `<home>/secrets.toml`
//! and the one place a pointer is followed.
//!
//! The file holds pointers, never values: a variable's name, a command, or a
//! reference a provider plugin resolves. A value exists only as a
//! [`Secret`], and nothing here logs, prints or quotes the file's text, a
//! command's arguments or a value.
//!
//! [`SecretsService`] resolves a plugin's declared secret in one order: its
//! entry in the file, which decides alone; else the daemon's variable
//! `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>` when it is set and not empty; else,
//! for a built-in plugin, the command its manifest names (`from_command`).
//! While the file cannot be used, every resolution fails with the file's
//! sentence and nothing else is tried; the log gives only its reason's
//! class, never a table or a key. Each resolution reads the file again
//! when it changed, which drops every memory of what commands answered.
//!
//! A provider pointer is resolved by its provider's command
//! ([`provider`]): the provider is a built-in plugin that fills the secrets
//! role, which the service asks the manager about through the
//! [`PluginsView`] the daemon gives it with [`SecretsService::connect`]. A
//! provider's own secrets never point at a provider. Through the same view,
//! a check renews each plugin of its scope that it finds resolving again.
//!
//! The service also resolves the agent's environment
//! ([`AgentEnvSource`]): each variable of `[agent_env]` by its entry alone,
//! four at a time. A variable that does not resolve is named in the
//! environment's sentence; the log names none, since each is a key of the
//! file.
//!
//! What the last resolution of each consumer (a plugin's secret, or a
//! variable) found, its origin, state and sentence, is kept in memory for
//! the overview, and a change of it is published as `secrets_updated`, which
//! carries nothing. A failure is logged at `warn` when its state or sentence
//! is new for its consumer, else at `debug`.

mod agent_env;
mod file;
mod mask;
mod pointer;
mod provider;
mod resolve;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures::future::Either;
use futures::stream::{self, StreamExt};
use smithagents_core::event::EventKind;
use smithagents_core::secrets::{
    AgentVariable, PluginSecrets, PointerInput, SecretOrigin, SecretState, SecretStatus,
    SecretsOverview, UnusedEntry,
};
use smithagents_plugin_host::{
    CommandFinder, Secret, SecretError, SecretSource, Unresolved, NOTHING_CONFIGURED,
};
use smithagents_plugin_protocol::{CommandDecl, Manifest, PluginId, SecretDecl};

use self::agent_env::push_credential_unresolved;
/// What the daemon's log gives for an agent environment that could not be
/// put together: a class that names no variable.
pub(crate) use self::agent_env::COULD_NOT as AGENT_ENV_CLASS;
/// What the daemon's log gives for a push credential that could not be put
/// together: a class that names nothing of the file.
pub(crate) use self::agent_env::PUSH_CREDENTIAL_COULD_NOT;
pub use self::agent_env::{AgentEnv, AgentEnvSource, EnvFailure, EnvRefusal, SkipFn};
pub use self::agent_env::{GitCredential, HeldGit};
use self::file::{
    shown, write_entry, Edit, Entries, FileRead, SecretsFile, Unusable, WriteError, AGENT_ENV,
    CONTAINER_GIT, GIT_TOKEN_KEY, MAX_AGENT_VARIABLES,
};
pub(crate) use self::mask::{masked_events, Masker};
/// The `PUT` route's `invalid_pointer` sentence for a command pointer, which
/// the app never sets.
pub(crate) use self::pointer::COMMAND_BY_HAND;
use self::pointer::{is_variable_name, Pointer, BAD_VARIABLE_NAME, PROVIDER_OWN_SECRET};
use self::provider::Provider;
use self::resolve::{Memory, Outcome, Source};
use crate::engine::container::{DEFAULT_GIT_HOST, DEFAULT_GIT_USER};
use crate::events::EventBus;
use crate::paths::Paths;
use crate::plugins::{LoadedPlugin, Origin, PluginsView};

/// How many of a check's secrets are resolved at once.
const CHECKED_AT_ONCE: usize = 4;

/// What a check resolves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckScope {
    /// Every secret every loaded plugin declares, and every variable of
    /// `[agent_env]`.
    All,
    /// The secrets the plugin with this id declares.
    Plugin(String),
    /// Every variable of `[agent_env]`.
    AgentEnv,
}

/// Why the service did not do what it was asked. Each message is a fixed
/// sentence or the file's own sentence (which names a table, a key or a
/// line, never what a line holds): never what the app sent. The file's
/// sentence is for the holder of the daemon's token only, and is never
/// logged: a table or a key can be a pasted token.
#[derive(Debug, thiserror::Error)]
pub enum SecretsError {
    #[error("no such plugin")]
    UnknownPlugin,
    #[error("the plugin declares no secret with that key")]
    NotDeclared,
    /// The pointer breaks a rule: the route's sentence for it (also a
    /// provider pointer for a provider's own secret).
    #[error("{0}")]
    InvalidPointer(&'static str),
    /// No loaded built-in plugin of that id provides secrets. Fixed: the
    /// provider's id is the app's own text, which a refusal never repeats. A
    /// provider pointer in the file resolves to a sentence that names it, as
    /// the overview's origin does.
    #[error("no plugin by that name provides secrets")]
    UnknownProvider,
    /// The file cannot be used, and is not written over: its sentence.
    #[error("{0}")]
    FileUnusable(String),
    /// The file system refused the write, or the edit would have made a file
    /// the daemon cannot read. The error's kind was logged.
    #[error("secrets.toml could not be written.")]
    Io,
    /// A variable of `[agent_env]` cannot be set by that name, or `[agent_env]`
    /// has no room for another: the route's sentence for it.
    #[error("{0}")]
    InvalidVariable(&'static str),
    /// `[agent_env]` has no variable of that name.
    #[error("no variable of that name")]
    VariableNotFound,
}

/// The daemon's secrets: what each plugin declares, where each points, its
/// last state, the agent's environment, and the edits the app asks for.
/// Cheap to clone; every clone is the same service.
#[derive(Clone)]
pub struct SecretsService {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    /// The daemon's home, where a provider's command runs.
    home: PathBuf,
    /// The loaded plugins by id, the first of each id.
    plugins: BTreeMap<String, Plugin>,
    /// Finds a provider's command, as `memory` finds a plugin's own.
    finder: CommandFinder,
    /// The manager's view, wired atomically at startup (`None` in standalone tests).
    view: Option<PluginsView>,
    /// The file as it was last read. Serialized by an async mutex and refreshed
    /// on Tokio's blocking pool so workers never perform blocking file I/O.
    file: Arc<tokio::sync::Mutex<SecretsFile>>,
    /// Cached snapshot of `file.current()` for sync [`SecretSource::forget`].
    last_read: Mutex<FileRead>,
    /// What commands answered, per source.
    memory: Memory,
    /// What the last resolution of each consumer found. Never held across an
    /// `.await`.
    found: Mutex<HashMap<Consumer, Found>>,
    /// The file's sentence the agent's environment last failed for; none
    /// since it was last asked for while the file could be used.
    env_unusable: Mutex<Option<String>>,
    /// The next resolution's ticket, taken under the file's lock when its
    /// plan is made: the order the resolutions began in.
    tickets: AtomicU64,
    bus: EventBus,
    /// Taken for a whole check: one check at a time.
    checking: tokio::sync::Mutex<()>,
    /// How many checks of everything have begun: raised by each once it
    /// holds `checking`.
    checks_begun: AtomicU64,
    /// Taken for every write of the file: two edits at once would each apply
    /// to the same read, and one would be lost. Held by the write itself, on
    /// its blocking thread, until it ends.
    writing: Arc<tokio::sync::Mutex<()>>,
}

/// A loaded plugin, as far as its secrets go.
struct Plugin {
    id: PluginId,
    name: String,
    /// In the manifest's order.
    secrets: Vec<Declared>,
    /// A built-in plugin's secrets role: it is a provider.
    provider: Option<Provider>,
}

/// One secret a plugin declares.
struct Declared {
    key: String,
    label: String,
    help: Option<String>,
    /// A built-in plugin's `from_command`, as the source it is followed by;
    /// an installed plugin's is never run.
    command: Option<Source>,
}

/// Who a resolution is for. What the last one found is kept per consumer.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Consumer {
    /// A plugin's declared secret: the plugin's id and the secret's key.
    Secret { plugin: String, key: String },
    /// A variable of `[agent_env]`, by name: a key of the file, which the log
    /// never names.
    Variable(String),
    /// `[container_git]`'s token: the push credential. Logged as "the push
    /// credential", never by its key.
    ContainerGit,
}

/// A variable of `[agent_env]` as the file was read, to be resolved.
struct Variable {
    name: String,
    /// Its entry: a variable has its entry and nothing else (no daemon
    /// variable, no plugin's command).
    source: Source,
    /// When its resolution began ([`Inner::tickets`]): when the file was read.
    ticket: u64,
}

/// What one resolution found, before it is recorded.
struct Settled {
    found: Found,
    answer: Result<Secret, Unresolved>,
    /// What the log says of a failure ([`resolve::logged`]); none for a
    /// value.
    logged: Option<String>,
}

/// What the last resolution of a consumer found, and when.
struct Found {
    /// When the resolution began, in the order of [`Inner::tickets`]: a
    /// record is replaced only by one that began later.
    ticket: u64,
    /// What the secret was taken from, whole (a command's every argument):
    /// none when nothing pointed anywhere. Never logged or printed.
    source: Option<Source>,
    state: SecretState,
    /// Why there is no value; `None` when there is one.
    sentence: Option<String>,
    /// The file could not be used, and `sentence` is the file's.
    by_the_file: bool,
    /// When the resolution ended: for an answer a command gave earlier and
    /// that is remembered, when it was asked for again, not when it ran.
    at: DateTime<Utc>,
}

impl Found {
    /// Whether the overview shows this record for a secret whose source is
    /// `source` now, while the file's sentence is `unusable` (`None` while
    /// the file can be used): only what was found under that very source
    /// (a command whose arguments changed is another, though the wire, which
    /// counts them, shows the same origin), and what the file's sentence
    /// decided only while that sentence stands.
    fn shown(&self, source: Option<&Source>, unusable: Option<&str>) -> bool {
        self.source.as_ref() == source
            && (!self.by_the_file || self.sentence.as_deref() == unusable)
    }
}

/// How a plugin's secret is resolved under the file as it was read. A
/// variable of `[agent_env]` is always followed to its entry.
enum Plan {
    /// The file cannot be used: its sentence and what the log says of it,
    /// and the source the secret is shown as taken from, as if the file had
    /// no entries.
    Unusable {
        source: Option<Source>,
        unusable: Unusable,
    },
    Follow(Source),
    /// Nothing points anywhere.
    Nothing,
}

/// One entry's edit, owned so that a blocking thread can write it.
enum Change {
    Set(Pointer),
    Remove,
}

impl SecretsService {
    /// Reads nothing and resolves nothing. Keeps, of each plugin id, the first.
    pub fn new(
        paths: &Paths,
        plugins: &[LoadedPlugin],
        finder: CommandFinder,
        bus: EventBus,
        view: Option<PluginsView>,
    ) -> SecretsService {
        let mut kept = BTreeMap::new();
        for loaded in plugins {
            kept.entry(loaded.manifest.id().to_string())
                .or_insert_with(|| Plugin::new(loaded));
        }
        SecretsService {
            inner: Arc::new(Inner {
                path: paths.secrets_path(),
                home: paths.home.clone(),
                plugins: kept,
                finder: finder.clone(),
                view,
                file: Arc::new(tokio::sync::Mutex::new(SecretsFile::new(
                    paths.secrets_path(),
                ))),
                last_read: Mutex::new(FileRead::Missing),
                memory: Memory::new(finder),
                found: Mutex::default(),
                env_unusable: Mutex::default(),
                tickets: AtomicU64::new(0),
                bus,
                checking: tokio::sync::Mutex::new(()),
                checks_begun: AtomicU64::new(0),
                writing: Arc::new(tokio::sync::Mutex::new(())),
            }),
        }
    }

    /// Runs nothing (it reads the file when it has changed).
    pub async fn overview(&self) -> SecretsOverview {
        self.inner.overview().await
    }

    /// Drops what is remembered for the scope, resolves it now, four at a time,
    /// renews the plugins it finds resolving again, and answers the overview.
    /// One check at a time; a second waits.
    ///
    /// Checks of everything are merged: one that waited while a check of
    /// everything began after it was asked answers the overview that check
    /// left, without running again (that check did this one's work since it
    /// was asked), so any number asked together run at most two. A check of
    /// one plugin is merged with nothing.
    ///
    /// Once the scope is resolved, each plugin of it that declares secrets,
    /// every one of which resolved, is renewed through the manager's view
    /// ([`PluginsView::renew_held`]): one held in `needs_auth` because a
    /// secret did not resolve runs again at once; any other is left as it is.
    /// A merged check renews nothing: the check that did its work did.
    ///
    /// The variables of `[agent_env]` (of a check of everything, or of the
    /// agent's environment) are those of the file as it is once the check's
    /// turn comes; none while it cannot be used. A check of the agent's
    /// environment drops what their sources answered, and is merged with
    /// nothing.
    pub async fn check(&self, scope: CheckScope) -> Result<SecretsOverview, SecretsError> {
        let inner = &self.inner;
        let plugins: Vec<&Plugin> = match &scope {
            CheckScope::All => inner.plugins.values().collect(),
            CheckScope::Plugin(id) => {
                vec![inner.plugins.get(id).ok_or(SecretsError::UnknownPlugin)?]
            }
            CheckScope::AgentEnv => Vec::new(),
        };
        let asked = inner.checks_begun.load(Ordering::SeqCst);
        let turn = inner.checking.lock().await;
        match &scope {
            CheckScope::All => {
                if inner.checks_begun.load(Ordering::SeqCst) != asked {
                    return Ok(inner.overview().await);
                }
                inner.checks_begun.fetch_add(1, Ordering::SeqCst);
                inner.memory.drop_all();
            }
            CheckScope::Plugin(_) => plugins.iter().for_each(|plugin| inner.forget(&plugin.id)),
            // Its variables are known once the file is read, below.
            CheckScope::AgentEnv => {}
        }
        let variables = match &scope {
            CheckScope::All | CheckScope::AgentEnv => inner.variables().await.unwrap_or_default(),
            CheckScope::Plugin(_) => Vec::new(),
        };
        if scope == CheckScope::AgentEnv {
            for variable in &variables {
                inner.memory.drop_source(&variable.source);
            }
        }
        // Made here, run below: a future does nothing until it is polled.
        // Each answers its plugin's place in `plugins` (none for a variable)
        // and whether it resolved; the value is dropped at once.
        let shared = &self.inner;
        let secrets = plugins.iter().enumerate().flat_map(|(at, plugin)| {
            plugin.secrets.iter().map(move |decl| {
                Either::Left(
                    async move { (Some(at), shared.resolve(plugin, decl).await.1.is_ok()) },
                )
            })
        });
        let env = variables.into_iter().map(move |variable| {
            Either::Right(async move { (None, shared.resolve_variable(variable).await.1.is_ok()) })
        });
        let resolutions: Vec<_> = secrets.chain(env).collect();
        let mut resolved = vec![true; plugins.len()];
        stream::iter(resolutions)
            .buffer_unordered(CHECKED_AT_ONCE)
            .for_each(|(at, ok)| {
                if let Some(at) = at {
                    resolved[at] &= ok;
                }
                std::future::ready(())
            })
            .await;
        // The push credential is listed with the variables, and checked with
        // them; its value, like theirs, is dropped at once.
        if scope == CheckScope::All {
            drop(inner.container_git().await);
        }
        // The view is asked holding none of the service's locks: the manager
        // may call `forget` meanwhile (enabling a plugin), and the next check
        // need not wait for the renewals.
        drop(turn);
        let resolving = plugins
            .iter()
            .zip(resolved)
            .filter(|(plugin, all)| *all && !plugin.secrets.is_empty())
            .map(|(plugin, _)| &plugin.id);
        inner.renew(resolving).await;
        Ok(inner.overview().await)
    }

    /// Writes the entry, resolves it once, answers its status. A provider
    /// pointer is refused for a provider's own secret (`InvalidPointer`) and
    /// when it names no loaded built-in plugin with the secrets role
    /// (`UnknownProvider`); its reference passed `is_reference` already.
    pub async fn set_pointer(
        &self,
        plugin: &str,
        key: &str,
        input: &PointerInput,
    ) -> Result<SecretStatus, SecretsError> {
        let (known, decl) = self.inner.declared(plugin, key)?;
        let pointer = Pointer::from_input(input).map_err(SecretsError::InvalidPointer)?;
        if let Pointer::Provider { provider, .. } = &pointer {
            if known.provider.is_some() {
                return Err(SecretsError::InvalidPointer(PROVIDER_OWN_SECRET));
            }
            if self.inner.provider(provider).is_none() {
                return Err(SecretsError::UnknownProvider);
            }
        }
        self.inner.write(plugin, key, Change::Set(pointer)).await?;
        Ok(self.inner.resolve(known, decl).await.0)
    }

    /// Removes the entry (nothing is written when there is none), resolves the
    /// secret once, answers its status.
    pub async fn remove_pointer(
        &self,
        plugin: &str,
        key: &str,
    ) -> Result<SecretStatus, SecretsError> {
        let (known, decl) = self.inner.declared(plugin, key)?;
        self.inner.write(plugin, key, Change::Remove).await?;
        Ok(self.inner.resolve(known, decl).await.0)
    }

    /// Adds or replaces the variable `name` of `[agent_env]`, resolves it
    /// once, answers its status. Checks, in this order, and writes nothing
    /// when one fails: the name is a variable's (`InvalidVariable`) and none
    /// of the daemon's (`InvalidVariable`); the pointer's rules
    /// (`InvalidPointer`); a provider pointer names a loaded built-in plugin
    /// that provides secrets (`UnknownProvider`); a new name finds
    /// `[agent_env]` with room for it (`InvalidVariable`), counted under the
    /// write's lock. A variable may point at a provider: it is no provider's
    /// own secret.
    pub async fn set_variable(
        &self,
        name: &str,
        input: &PointerInput,
    ) -> Result<AgentVariable, SecretsError> {
        if !is_variable_name(name) {
            return Err(SecretsError::InvalidVariable(BAD_VARIABLE_NAME));
        }
        if CommandDecl::is_reserved_env_name(name) {
            return Err(SecretsError::InvalidVariable(agent_env::RESERVED_VARIABLE));
        }
        let pointer = Pointer::from_input(input).map_err(SecretsError::InvalidPointer)?;
        if let Pointer::Provider { provider, .. } = &pointer {
            if self.inner.provider(provider).is_none() {
                return Err(SecretsError::UnknownProvider);
            }
        }
        let source = Source::File(pointer.clone());
        let room = |read: &FileRead| {
            if has_room(read, name) {
                Ok(())
            } else {
                Err(SecretsError::InvalidVariable(agent_env::TOO_MANY_VARIABLES))
            }
        };
        self.inner
            .write_if(AGENT_ENV, name, Change::Set(pointer), room)
            .await?;
        // What was written is resolved, also when the owner has changed the
        // file by hand since: the overview shows it only while the entry
        // still points there.
        let ticket = self.inner.with_file(|_| self.inner.ticket()).await;
        let variable = Variable {
            name: name.to_owned(),
            source,
            ticket,
        };
        Ok(self.inner.resolve_variable(variable).await.0)
    }

    /// Removes the variable `name` of `[agent_env]`, and the table with its
    /// last variable. `VariableNotFound`, and nothing written, when the file
    /// has no such entry.
    ///
    /// What was found for the variable is forgotten, so that one of that
    /// name added again (by hand, with the same pointer) is `unchecked`, and
    /// its first failure is a warning. What a resolution that began after
    /// the removal's turn came (a set of the same name) found is kept.
    pub async fn remove_variable(&self, name: &str) -> Result<(), SecretsError> {
        // Taken under the write's lock, before the write.
        let mut removed_at = 0;
        let turn = |_: &FileRead| {
            removed_at = self.inner.ticket();
            Ok(())
        };
        if !self
            .inner
            .write_if(AGENT_ENV, name, Change::Remove, turn)
            .await?
        {
            return Err(SecretsError::VariableNotFound);
        }
        self.inner.forget_variable(name, removed_at);
        Ok(())
    }
}

#[async_trait]
impl AgentEnvSource for SecretsService {
    /// Each variable by its entry alone, never the daemon's own variable or
    /// a plugin's command. A failure of the file is logged as its reason's
    /// class; each variable's, by its state and what [`resolve::logged`]
    /// gives, never by its name. Each at `warn` when it is new, else at
    /// `debug`.
    async fn agent_env(&self) -> Result<AgentEnv, String> {
        self.inner
            .agent_env(&|_| false)
            .await
            .map_err(|failure| failure.sentence())
    }

    /// The same, with the variables `skip` says yes to never resolved.
    async fn agent_env_except(
        &self,
        skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
    ) -> Result<AgentEnv, String> {
        self.inner
            .agent_env(skip)
            .await
            .map_err(|failure| failure.sentence())
    }

    /// `[container_git]`'s token resolved now, with its user: none when the
    /// file has no token. A failure is logged as the resolution's class,
    /// never the sentence, which can name a command.
    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        self.inner.container_git().await
    }

    /// `[container_git]`'s host as the file gives it (`github.com` when the
    /// file has a token and no host); nothing is resolved.
    async fn container_git_host(&self) -> Option<String> {
        self.inner.container_git_host().await
    }
}

impl SecretsService {
    /// The agents' environment as [`AgentEnvSource::agent_env_except`]
    /// resolves it, its failure in parts: the sign-in service tells a sign-in
    /// variable that does not resolve from any other failure.
    ///
    /// # Errors
    /// [`EnvFailure`] when the file cannot be used or a variable does not
    /// resolve.
    pub async fn agent_env_parts(
        &self,
        skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
    ) -> Result<AgentEnv, EnvFailure> {
        self.inner.agent_env(skip).await
    }
}

#[async_trait]
impl SecretSource for SecretsService {
    /// The value, or none; never an error, so the plugin host's default
    /// `resolve`, which logs an error's text, is never reached with one.
    async fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Secret>, SecretError> {
        Ok(self.resolve(plugin, key).await.ok())
    }

    /// The value of a secret the plugin declares, or the sentence that says
    /// why there is none. A plugin or a key the service does not know follows
    /// nothing: a plugin only ever reaches the secrets it declares.
    async fn resolve(&self, plugin: &PluginId, key: &str) -> Result<Secret, Unresolved> {
        match self.inner.declared(plugin.as_ref(), key) {
            Ok((plugin, decl)) => self.inner.resolve(plugin, decl).await.1,
            Err(_) => Err(Unresolved(NOTHING_CONFIGURED.to_string())),
        }
    }

    /// Drops what the plugin's sources answered: its own commands and its
    /// entries in the file as last read (a source another plugin shares is
    /// dropped for both); and, for a provider, what every reference of it
    /// answered, so that enabling it counts at once. A forget does not read
    /// the file: a change not yet read drops everything when it is.
    fn forget(&self, plugin: &PluginId) {
        self.inner.forget(plugin);
    }
}

impl Plugin {
    fn new(loaded: &LoadedPlugin) -> Plugin {
        let manifest = &loaded.manifest;
        let built_in = match loaded.origin {
            Origin::Builtin => true,
            Origin::Installed => false,
        };
        Plugin {
            id: manifest.id().clone(),
            name: manifest.name().to_owned(),
            secrets: manifest
                .secrets()
                .iter()
                .map(|decl| Declared {
                    key: decl.key.clone(),
                    label: decl.label.clone(),
                    help: decl.help.clone(),
                    command: built_in.then(|| own_command(manifest, decl)).flatten(),
                })
                .collect(),
            provider: Provider::of(loaded),
        }
    }

    fn declares(&self, key: &str) -> bool {
        self.secrets.iter().any(|decl| decl.key == key)
    }
}

/// A built-in plugin's `from_command`: the command it names, labelled as the
/// manifest's `[[commands]]` entry of that name (which the manifest's checks
/// say is there), with the secret's help.
fn own_command(manifest: &Manifest, decl: &SecretDecl) -> Option<Source> {
    let source = decl.from_command.as_ref()?;
    let command = manifest
        .commands()
        .iter()
        .find(|c| c.name == source.command)?;
    Some(Source::PluginCommand {
        command: command.name.clone(),
        args: source.args.clone(),
        label: command.label.clone(),
        help: decl.help.clone(),
    })
}

impl Declared {
    /// The secret's status under `origin`: what `shown` says, else
    /// `unchecked`, with the hosts git is given it for.
    fn status(
        &self,
        origin: SecretOrigin,
        shown: Option<&Found>,
        git_hosts: Vec<String>,
    ) -> SecretStatus {
        SecretStatus {
            key: self.key.clone(),
            label: self.label.clone(),
            help: self.help.clone(),
            origin,
            state: shown.map_or(SecretState::Unchecked, |found| found.state),
            message: shown.and_then(|found| found.sentence.clone()),
            checked_at: shown.map(|found| found.at),
            git_hosts,
        }
    }
}

impl Inner {
    /// The plugin and its declaration of `key`.
    fn declared(&self, plugin: &str, key: &str) -> Result<(&Plugin, &Declared), SecretsError> {
        let plugin = self
            .plugins
            .get(plugin)
            .ok_or(SecretsError::UnknownPlugin)?;
        let decl = plugin
            .secrets
            .iter()
            .find(|decl| decl.key == key)
            .ok_or(SecretsError::NotDeclared)?;
        Ok((plugin, decl))
    }

    /// The provider of that id: a loaded built-in plugin that fills the
    /// secrets role.
    fn provider(&self, id: &PluginId) -> Option<(&Plugin, &Provider)> {
        let plugin = self.plugins.get(id.as_ref())?;
        Some((plugin, plugin.provider.as_ref()?))
    }

    /// `f` of the file as it is now. A file that changed since the last read
    /// is read again on Tokio's blocking pool, and every memory dropped before
    /// the lock is let go, so no entry of the new file is followed to an answer
    /// remembered under the old one; the change is then published.
    async fn with_file<T>(&self, f: impl FnOnce(&SecretsFile) -> T) -> T {
        let guard = self.file.clone().lock_owned().await;
        let (guard, changed) = match tokio::task::spawn_blocking(move || {
            let mut guard = guard;
            let changed = guard.refresh();
            (guard, changed)
        })
        .await
        {
            Ok(pair) => pair,
            Err(e) => {
                tracing::error!(panicked = e.is_panic(), "secrets file refresh failed");
                (self.file.clone().lock_owned().await, false)
            }
        };
        if changed {
            self.memory.drop_all();
        }
        *lock(&self.last_read) = guard.current().clone();
        let out = f(&guard);
        drop(guard);
        if changed {
            self.publish();
        }
        out
    }

    /// After the service wrote the file: it is read again on Tokio's blocking
    /// pool, every memory is dropped and the write is published, also when the
    /// write was the first sight of the file.
    async fn written(&self) {
        let guard = self.file.clone().lock_owned().await;
        let guard = match tokio::task::spawn_blocking(move || {
            let mut guard = guard;
            guard.refresh();
            guard
        })
        .await
        {
            Ok(guard) => guard,
            Err(e) => {
                tracing::error!(panicked = e.is_panic(), "secrets file refresh failed");
                self.file.clone().lock_owned().await
            }
        };
        self.memory.drop_all();
        *lock(&self.last_read) = guard.current().clone();
        drop(guard);
        self.publish();
    }

    fn publish(&self) {
        self.bus.publish(EventKind::SecretsUpdated {});
    }

    /// The next resolution's ticket. Taken under the file's lock, when the
    /// resolution's plan is made.
    fn ticket(&self) -> u64 {
        self.tickets.fetch_add(1, Ordering::Relaxed)
    }

    /// Resolves a declared secret by the order, records what it found, and
    /// answers its status and its value or sentence (see [`Inner::finish`]
    /// for the log). Takes the service's own handle, which a provider's
    /// resolution resolves the provider's own secrets with.
    async fn resolve(
        self: &Arc<Self>,
        plugin: &Plugin,
        decl: &Declared,
    ) -> (SecretStatus, Result<Secret, Unresolved>) {
        let (ticket, plan) = self
            .with_file(|file| (self.ticket(), plan(file.current(), plugin, decl)))
            .await;
        let settled = self.settle(ticket, plan, plugin.provider.is_some()).await;
        let found = &settled.found;
        let hosts = self.git_hosts(plugin.id.as_ref(), &decl.key);
        let status = decl.status(origin_of(found.source.as_ref()), Some(found), hosts);
        let consumer = Consumer::Secret {
            plugin: plugin.id.to_string(),
            key: decl.key.clone(),
        };
        (status, self.finish(&consumer, settled))
    }

    /// Resolves a variable of `[agent_env]` by its entry, records what it
    /// found, and answers its status and its value or sentence (see
    /// [`Inner::finish`] for the log).
    async fn resolve_variable(
        self: &Arc<Self>,
        variable: Variable,
    ) -> (AgentVariable, Result<Secret, Unresolved>) {
        let Variable {
            name,
            source,
            ticket,
        } = variable;
        let settled = self.settle(ticket, Plan::Follow(source), false).await;
        let found = &settled.found;
        let status = variable_status(&name, origin_of(found.source.as_ref()), Some(found));
        (status, self.finish(&Consumer::Variable(name), settled))
    }

    /// Resolves `[container_git]`'s token by its entry, as
    /// [`Inner::resolve_variable`] does a variable, and records what it found
    /// for the push credential.
    async fn resolve_container_git(
        self: &Arc<Self>,
        pointer: Pointer,
        ticket: u64,
    ) -> (AgentVariable, Result<Secret, Unresolved>) {
        let settled = self
            .settle(ticket, Plan::Follow(Source::File(pointer)), false)
            .await;
        let found = &settled.found;
        let status = variable_status(GIT_TOKEN_KEY, origin_of(found.source.as_ref()), Some(found));
        (status, self.finish(&Consumer::ContainerGit, settled))
    }

    /// The host of `[container_git]`'s token, read from the file as it is now
    /// with no resolution: none when the file is missing or unusable or has
    /// no token.
    async fn container_git_host(self: &Arc<Self>) -> Option<String> {
        self.with_file(|file| match file.current() {
            FileRead::Read(entries) if container_git_pointer(entries).is_some() => Some(
                file.git_host()
                    .map_or_else(|| DEFAULT_GIT_HOST.to_owned(), str::to_ascii_lowercase),
            ),
            _ => None,
        })
        .await
    }

    /// The push credential of the file as it is now: none when it has no
    /// `[container_git].token`; the sentence that says why when the file
    /// cannot be used or the token does not resolve.
    async fn container_git(self: &Arc<Self>) -> Result<Option<GitCredential>, String> {
        let (ticket, read, user, host) = self
            .with_file(|file| {
                (
                    self.ticket(),
                    file.current().clone(),
                    file.git_user().map(str::to_owned),
                    file.git_host().map(str::to_ascii_lowercase),
                )
            })
            .await;
        let pointer = match &read {
            FileRead::Missing => return Ok(None),
            FileRead::Unusable(unusable) => {
                return Err(push_credential_unresolved(unusable.sentence()))
            }
            FileRead::Read(entries) => match container_git_pointer(entries) {
                Some(pointer) => pointer.clone(),
                None => return Ok(None),
            },
        };
        match self.resolve_container_git(pointer, ticket).await.1 {
            Ok(token) => Ok(Some(GitCredential {
                user: user.unwrap_or_else(|| DEFAULT_GIT_USER.to_owned()),
                host: host.unwrap_or_else(|| DEFAULT_GIT_HOST.to_owned()),
                token,
            })),
            Err(Unresolved(sentence)) => Err(push_credential_unresolved(&sentence)),
        }
    }

    /// What `plan` comes to, for a provider's own secret when
    /// `providers_own`, in a resolution that began at `ticket`.
    async fn settle(self: &Arc<Self>, ticket: u64, plan: Plan, providers_own: bool) -> Settled {
        let by_the_file = matches!(plan, Plan::Unusable { .. });
        let (source, outcome) = match plan {
            Plan::Unusable { source, unusable } => (source, Outcome::unusable(&unusable)),
            Plan::Nothing => (
                None,
                Outcome::missing(SecretState::NotSet, NOTHING_CONFIGURED),
            ),
            Plan::Follow(source) => {
                let outcome = self.follow(providers_own, &source).await;
                (Some(source), outcome)
            }
        };
        let (state, answer, logged) = match outcome {
            Outcome::Value(secret) => (SecretState::Ok, Ok(secret), None),
            Outcome::Missing {
                state,
                sentence,
                log,
            } => {
                let logged = resolve::logged(source.as_ref(), state, &sentence, log.as_deref());
                let logged = logged.to_owned();
                (state, Err(Unresolved(sentence)), Some(logged))
            }
        };
        let found = Found {
            ticket,
            source,
            state,
            sentence: answer
                .as_ref()
                .err()
                .map(|Unresolved(sentence)| sentence.clone()),
            by_the_file,
            at: Utc::now(),
        };
        Settled {
            found,
            answer,
            logged,
        }
    }

    /// Records what `settled` found for `consumer`, logs a failure, and
    /// answers the value or the sentence. The log never holds text from
    /// `secrets.toml`: a plugin's secret is named by its plugin and key (the
    /// manifest's), a variable not at all (its name is a key of the file);
    /// then the state, and what [`resolve::logged`] gives (while the file
    /// cannot be used, its reason's class). At `warn` when the state or the
    /// sentence is not what was last found for the consumer, else at `debug`:
    /// a queued intent asks at every pass of the queue.
    fn finish(&self, consumer: &Consumer, settled: Settled) -> Result<Secret, Unresolved> {
        let Settled {
            found,
            answer,
            logged,
        } = settled;
        let state = found.state.name();
        let new = self.record(consumer, found);
        let Some(logged) = logged else {
            return answer;
        };
        match consumer {
            Consumer::Secret { plugin, key } if new => tracing::warn!(
                plugin = %plugin,
                key = %key,
                state = %state,
                "a secret did not resolve: {logged}"
            ),
            Consumer::Secret { plugin, key } => tracing::debug!(
                plugin = %plugin,
                key = %key,
                state = %state,
                "a secret did not resolve: {logged}"
            ),
            Consumer::Variable(_) if new => tracing::warn!(
                state = %state,
                "a variable of the agent's environment did not resolve: {logged}"
            ),
            Consumer::Variable(_) => tracing::debug!(
                state = %state,
                "a variable of the agent's environment did not resolve: {logged}"
            ),
            Consumer::ContainerGit if new => tracing::warn!(
                state = %state,
                "the push credential did not resolve: {logged}"
            ),
            Consumer::ContainerGit => tracing::debug!(
                state = %state,
                "the push credential did not resolve: {logged}"
            ),
        }
        answer
    }

    /// The variables of `[agent_env]` in the file as it is now, by name, each
    /// with the ticket of its resolution; or why the file cannot be used.
    async fn variables(&self) -> Result<Vec<Variable>, Unusable> {
        self.with_file(|file| match file.current() {
            FileRead::Missing => Ok(Vec::new()),
            FileRead::Unusable(unusable) => Err(unusable.clone()),
            FileRead::Read(entries) => Ok(agent_env_entries(entries)
                .map(|(name, pointer)| Variable {
                    name: name.to_owned(),
                    source: Source::File(pointer.clone()),
                    ticket: self.ticket(),
                })
                .collect()),
        })
        .await
    }

    /// Every variable of `[agent_env]`, resolved four at a time, or the
    /// sentence that names each that did not resolve, or the file's.
    /// A variable `skip` says yes to is left out before anything resolves.
    async fn agent_env(
        self: &Arc<Self>,
        skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
    ) -> Result<AgentEnv, EnvFailure> {
        let variables = self.variables().await;
        self.env_by_the_file(variables.as_ref().err());
        let mut variables =
            variables.map_err(|unusable| EnvFailure::File(unusable.sentence().to_owned()))?;
        variables.retain(|variable| !skip(&variable.name));
        let resolved: Vec<(String, Result<Secret, Unresolved>)> = stream::iter(variables)
            .map(move |variable| async move {
                let name = variable.name.clone();
                (name, self.resolve_variable(variable).await.1)
            })
            .buffer_unordered(CHECKED_AT_ONCE)
            .collect()
            .await;
        let (mut values, mut failed) = (Vec::new(), Vec::new());
        for (name, answer) in resolved {
            match answer {
                Ok(value) => values.push((name, value)),
                Err(Unresolved(sentence)) => failed.push((name, sentence)),
            }
        }
        if failed.is_empty() {
            Ok(AgentEnv::new(values))
        } else {
            failed.sort();
            Err(EnvFailure::Variables(failed))
        }
    }

    /// Logs that the agent's environment failed for the file (`Some`): its
    /// reason's class, at `warn` when the file's sentence is not the one it
    /// last failed for, else at `debug`. `None`: the file could be used.
    fn env_by_the_file(&self, unusable: Option<&Unusable>) {
        let sentence = unusable.map(|unusable| unusable.sentence().to_owned());
        let new = {
            let mut last = lock(&self.env_unusable);
            let new = *last != sentence;
            *last = sentence;
            new
        };
        let Some(unusable) = unusable else {
            return;
        };
        let logged = agent_env::file_unusable_logged(unusable.logged());
        if new {
            tracing::warn!("{logged}");
        } else {
            tracing::debug!("{logged}");
        }
    }

    /// The outcome of `source`, from which a secret (a provider's own when
    /// `providers_own`) or a variable is taken. A variable or a command is
    /// the memory's to follow. A provider pointer is followed here:
    ///
    /// - for a provider's own secret it is refused, so a chain of pointers
    ///   has one provider in it at most and nothing waits on itself;
    /// - one that names no provider is answered at once, and not
    ///   remembered;
    /// - while the manager says the provider's commands may not run (it is
    ///   disabled, failed or did not load, the daemon is stopping, or the
    ///   manager is gone), it is turned off, without reading or filling the
    ///   memory: nothing it answered before is given;
    /// - any other is resolved by its provider's command, which is
    ///   remembered and run once for every asker of the same reference.
    ///
    /// A provider comes back on only by being enabled or given settings,
    /// which forget what its references answered; so nothing it answered
    /// before a turn-off outlives it.
    async fn follow(self: &Arc<Self>, providers_own: bool, source: &Source) -> Outcome {
        let Source::File(Pointer::Provider {
            provider,
            reference,
        }) = source
        else {
            return self.memory.follow(source).await;
        };
        if providers_own {
            return provider::own_secret();
        }
        let Some((known, _)) = self.provider(provider) else {
            return provider::unknown(provider);
        };
        if !self
            .view
            .as_ref()
            .is_some_and(|view| view.commands_usable(provider.as_ref()))
        {
            return provider::turned_off(&known.name);
        }
        let svc = SecretsService {
            inner: Arc::clone(self),
        };
        self.memory
            .remember(
                source,
                provider::resolve_reference(&svc, provider, reference),
            )
            .await
    }

    /// Keeps `found` as the consumer's last state, unless a resolution that
    /// began later has recorded already (one that took a memory before a
    /// drop can end after a newer one), and publishes when the state or the
    /// sentence the overview showed for its source changed: what was found
    /// under another source showed as `unchecked`, which no resolution finds.
    ///
    /// True when `found`'s state or sentence is not the one last found for
    /// the consumer, under any source (also when nothing was found yet): what
    /// the log warns of.
    fn record(&self, consumer: &Consumer, found: Found) -> bool {
        let (changed, new) = {
            let mut all = lock(&self.found);
            let was = all.get(consumer);
            let new =
                !was.is_some_and(|was| was.state == found.state && was.sentence == found.sentence);
            if was.is_some_and(|was| was.ticket > found.ticket) {
                return new;
            }
            let same = was.is_some_and(|was| {
                was.source == found.source
                    && was.state == found.state
                    && was.sentence == found.sentence
                    && was.by_the_file == found.by_the_file
            });
            all.insert(consumer.clone(), found);
            (!same, new)
        };
        if changed {
            self.publish();
        }
        new
    }

    /// Forgets what was last found for the variable `name`, when the
    /// resolution that found it began before `ticket`.
    fn forget_variable(&self, name: &str, ticket: u64) {
        let consumer = Consumer::Variable(name.to_owned());
        let mut all = lock(&self.found);
        if all
            .get(&consumer)
            .is_some_and(|found| found.ticket < ticket)
        {
            all.remove(&consumer);
        }
    }

    fn forget(&self, plugin: &PluginId) {
        let mut sources: Vec<Source> = self
            .plugins
            .get(plugin.as_ref())
            .into_iter()
            .flat_map(|known| known.secrets.iter().filter_map(|decl| decl.command.clone()))
            .collect();
        if let FileRead::Read(entries) = &*lock(&self.last_read) {
            sources.extend(
                entries
                    .iter()
                    .filter(|((table, _), _)| table == plugin.as_ref())
                    .map(|(_, pointer)| Source::File(pointer.clone())),
            );
        }
        for source in &sources {
            self.memory.drop_source(source);
        }
        // What the provider of that id answered for any plugin's reference.
        if self.provider(plugin).is_some() {
            self.memory.drop_provider(plugin);
        }
    }

    /// Asks the manager to renew each of `plugins`, one after another, whose
    /// declared secrets a check found all resolving. The manager renews only
    /// a plugin it holds in `needs_auth` because a secret did not resolve,
    /// under that plugin's own locks (`config_writes`, then `live`); it
    /// leaves any other as it is. Nothing before `connect`. The caller holds
    /// none of the service's locks.
    async fn renew(&self, plugins: impl Iterator<Item = &PluginId>) {
        let Some(view) = self.view.as_ref() else {
            return;
        };
        for plugin in plugins {
            view.renew_held(plugin.as_ref()).await;
        }
    }

    async fn overview(self: &Arc<Self>) -> SecretsOverview {
        let (file, unusable, sources, variables, unused, push) = self
            .with_file(|file| {
                let read = file.current();
                // The file's sentence while it cannot be used.
                let unusable = match read {
                    FileRead::Unusable(unusable) => Some(unusable.sentence().to_owned()),
                    FileRead::Missing | FileRead::Read(_) => None,
                };
                let sources: Vec<Vec<Option<Source>>> = self
                    .plugins
                    .values()
                    .map(|plugin| {
                        plugin
                            .secrets
                            .iter()
                            .map(|decl| source_now(read, plugin, decl))
                            .collect()
                    })
                    .collect();
                // By name: the entries are sorted by table, then key.
                let variables: Vec<(String, Source)> = match read {
                    FileRead::Read(entries) => agent_env_entries(entries)
                        .map(|(name, pointer)| (name.to_owned(), Source::File(pointer.clone())))
                        .collect(),
                    FileRead::Missing | FileRead::Unusable(_) => Vec::new(),
                };
                let push = push_source(read);
                (
                    file.status(),
                    unusable,
                    sources,
                    variables,
                    self.unused(read),
                    push,
                )
            })
            .await;
        // Asks the manager and probes PATH on Tokio's blocking pool, holding
        // none of the service's locks.
        let shared = Arc::clone(self);
        let providers = tokio::task::spawn_blocking(move || {
            shared
                .plugins
                .values()
                .filter_map(|plugin| {
                    Some(provider::info(&shared, plugin, plugin.provider.as_ref()?))
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_else(|e| {
            tracing::error!(panicked = e.is_panic(), "secrets provider overview failed");
            Vec::new()
        });
        let found = lock(&self.found);
        let plugins = self
            .plugins
            .values()
            .zip(sources)
            .filter(|(plugin, _)| !plugin.secrets.is_empty())
            .map(|(plugin, sources)| {
                self.plugin_secrets(plugin, sources, &found, unusable.as_deref())
            })
            .collect();
        let agent_env = variables
            .into_iter()
            .map(|(name, source)| {
                let shown = found
                    .get(&Consumer::Variable(name.clone()))
                    .filter(|found| found.shown(Some(&source), unusable.as_deref()));
                variable_status(&name, source.origin(), shown)
            })
            .collect();
        let container_git = push_status(push, &found, unusable.as_deref());
        SecretsOverview {
            file,
            providers,
            plugins,
            agent_env,
            container_git,
            unused,
        }
    }

    /// The hosts git is given the secret `key` of `plugin` for, while that
    /// plugin is on and can run, from the manager's view; empty without one.
    /// Takes no lock.
    fn git_hosts(&self, plugin: &str, key: &str) -> Vec<String> {
        self.view
            .as_ref()
            .map(|view| view.git_hosts(plugin, key))
            .unwrap_or_default()
    }

    /// One plugin's secrets as the overview shows them: each declared secret's
    /// status, with what `found` holds for it and the hosts git is given it
    /// for. Called under the caller's `found` guard, with the map that guard
    /// holds; it never locks `found` (a `std::sync::Mutex`: a second lock
    /// would hang) nor any other lock. Its calls take none: `Inner::git_hosts`,
    /// `Found::shown`, `origin_of` and `Declared::status`.
    fn plugin_secrets(
        &self,
        plugin: &Plugin,
        sources: Vec<Option<Source>>,
        found: &HashMap<Consumer, Found>,
        unusable: Option<&str>,
    ) -> PluginSecrets {
        let secrets = plugin
            .secrets
            .iter()
            .zip(sources)
            .map(|(decl, source)| {
                let consumer = Consumer::Secret {
                    plugin: plugin.id.to_string(),
                    key: decl.key.clone(),
                };
                let shown = found
                    .get(&consumer)
                    .filter(|found| found.shown(source.as_ref(), unusable));
                let hosts = self.git_hosts(plugin.id.as_ref(), &decl.key);
                decl.status(origin_of(source.as_ref()), shown, hosts)
            })
            .collect();
        PluginSecrets {
            plugin_id: plugin.id.to_string(),
            name: plugin.name.clone(),
            secrets,
        }
    }

    /// The file's entries whose table is no loaded plugin or whose key that
    /// plugin does not declare, by name as a sentence shows it. None while
    /// the file cannot be used. `[agent_env]` is no plugin's table: its
    /// entries are the agent's environment, never unused; nor is
    /// `[container_git]`: its token is the push credential.
    fn unused(&self, read: &FileRead) -> Vec<UnusedEntry> {
        let FileRead::Read(entries) = read else {
            return Vec::new();
        };
        let mut unused: Vec<UnusedEntry> = entries
            .keys()
            .filter(|(table, key)| {
                table != AGENT_ENV
                    && table != CONTAINER_GIT
                    && !self
                        .plugins
                        .get(table)
                        .is_some_and(|plugin| plugin.declares(key))
            })
            .map(|(table, key)| UnusedEntry {
                table: shown(table),
                key: shown(key),
            })
            .collect();
        unused.sort_by(|a, b| (&a.table, &a.key).cmp(&(&b.table, &b.key)));
        unused
    }

    /// Applies `change` to `table.key` under the one write lock, on a
    /// blocking thread, then reads the file again. True when the file
    /// changed; false when there was nothing to change (removing what is not
    /// there). A refusal names the file's sentence, or logs the error's kind
    /// only.
    async fn write(&self, table: &str, key: &str, change: Change) -> Result<bool, SecretsError> {
        self.write_if(table, key, change, |_| Ok(())).await
    }

    /// [`Inner::write`], once `allowed` agrees with the file as it is when
    /// the write's turn has come: no other write of the service's comes
    /// between the two. A refusal of `allowed` writes nothing.
    async fn write_if(
        &self,
        table: &str,
        key: &str,
        change: Change,
        allowed: impl FnOnce(&FileRead) -> Result<(), SecretsError>,
    ) -> Result<bool, SecretsError> {
        let turn = self.writing.clone().lock_owned().await;
        self.with_file(|file| allowed(file.current())).await?;
        let (path, table, key) = (self.path.clone(), table.to_owned(), key.to_owned());
        let written = tokio::task::spawn_blocking(move || {
            // Held until the write ends, also when its caller stops waiting.
            let _turn = turn;
            let edit = match &change {
                Change::Set(pointer) => Edit::Set {
                    table: &table,
                    key: &key,
                    pointer,
                },
                Change::Remove => Edit::Remove {
                    table: &table,
                    key: &key,
                },
            };
            write_entry(&path, edit)
        })
        .await;
        match written {
            Ok(Ok(true)) => {
                self.written().await;
                Ok(true)
            }
            Ok(Ok(false)) => Ok(false),
            Ok(Err(WriteError::Unusable(sentence))) => Err(SecretsError::FileUnusable(sentence)),
            Ok(Err(WriteError::Io(e))) => {
                tracing::warn!(kind = ?e.kind(), "secrets.toml could not be written");
                Err(SecretsError::Io)
            }
            Err(_) => {
                tracing::warn!("secrets.toml could not be written: the write did not finish");
                Err(SecretsError::Io)
            }
        }
    }
}

/// How `decl` is resolved under the file as `read`.
fn plan(read: &FileRead, plugin: &Plugin, decl: &Declared) -> Plan {
    let chosen = match read {
        FileRead::Unusable(unusable) => {
            return Plan::Unusable {
                source: choose(None, plugin, decl),
                unusable: unusable.clone(),
            }
        }
        FileRead::Missing => choose(None, plugin, decl),
        FileRead::Read(entries) => choose(Some(entries), plugin, decl),
    };
    chosen.map_or(Plan::Nothing, Plan::Follow)
}

/// Where `decl` is taken from now, as the overview shows it: while the file
/// cannot be used, as if it had no entries.
fn source_now(read: &FileRead, plugin: &Plugin, decl: &Declared) -> Option<Source> {
    let entries = match read {
        FileRead::Read(entries) => Some(entries),
        FileRead::Missing | FileRead::Unusable(_) => None,
    };
    choose(entries, plugin, decl)
}

/// A source as the wire shows it.
fn origin_of(source: Option<&Source>) -> SecretOrigin {
    source.map_or(SecretOrigin::None, Source::origin)
}

/// The entries of `[agent_env]`: each variable's name and pointer, by name.
fn agent_env_entries(entries: &Entries) -> impl Iterator<Item = (&str, &Pointer)> {
    entries
        .iter()
        .filter(|((table, _), _)| table == AGENT_ENV)
        .map(|((_, name), pointer)| (name.as_str(), pointer))
}

/// `[container_git]`'s token pointer, when the file has one.
fn container_git_pointer(entries: &Entries) -> Option<&Pointer> {
    entries.get(&(CONTAINER_GIT.to_owned(), GIT_TOKEN_KEY.to_owned()))
}

/// Where the push credential's token is taken from now, as the overview shows
/// it: none while the file cannot be used.
fn push_source(read: &FileRead) -> Option<Source> {
    match read {
        FileRead::Read(entries) => container_git_pointer(entries).map(|p| Source::File(p.clone())),
        FileRead::Missing | FileRead::Unusable(_) => None,
    }
}

/// The push credential's token as the overview shows it, from `source`
/// (none when the file has none): what was last found under that very
/// source, else `unchecked`.
fn push_status(
    source: Option<Source>,
    found: &HashMap<Consumer, Found>,
    unusable: Option<&str>,
) -> Option<AgentVariable> {
    let source = source?;
    let shown = found
        .get(&Consumer::ContainerGit)
        .filter(|found| found.shown(Some(&source), unusable));
    Some(variable_status(GIT_TOKEN_KEY, source.origin(), shown))
}

/// Whether `[agent_env]`, as `read`, has the variable `name` already or
/// room for one more. A file that cannot be used is the write's to refuse.
fn has_room(read: &FileRead, name: &str) -> bool {
    let FileRead::Read(entries) = read else {
        return true;
    };
    entries.contains_key(&(AGENT_ENV.to_owned(), name.to_owned()))
        || agent_env_entries(entries).count() < MAX_AGENT_VARIABLES
}

/// A variable's status under `origin`: what `shown` says, else `unchecked`;
/// and its warning ([`agent_env::pointer_warning`]).
fn variable_status(name: &str, origin: SecretOrigin, shown: Option<&Found>) -> AgentVariable {
    AgentVariable {
        name: name.to_owned(),
        warning: agent_env::pointer_warning(name, &origin),
        origin,
        state: shown.map_or(SecretState::Unchecked, |found| found.state),
        message: shown.and_then(|found| found.sentence.clone()),
        checked_at: shown.map(|found| found.at),
    }
}

/// The source of a plugin's secret, by the order: its entry in `entries`,
/// which decides alone; else the daemon's variable when it is set and not
/// empty (a value that is not UTF-8 is set, and fails with its sentence);
/// else a built-in plugin's own command. `None`: nothing points anywhere.
fn choose(entries: Option<&Entries>, plugin: &Plugin, decl: &Declared) -> Option<Source> {
    let entry = entries.and_then(|entries| entries.get(&(plugin.id.to_string(), decl.key.clone())));
    if let Some(pointer) = entry {
        return Some(Source::File(pointer.clone()));
    }
    if let Some(name) = daemon_variable(&plugin.id, &decl.key) {
        if std::env::var_os(&name).is_some_and(|value| !value.is_empty()) {
            return Some(Source::DaemonVariable(name));
        }
    }
    decl.command.clone()
}

/// `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`, upper case with `-` as `_`. Neither
/// a plugin id nor a valid secret key can contain `--` or end in `-`, so the
/// double underscore separates them unambiguously: no two (plugin, key) pairs
/// share a name. A key outside the manifest's rule has no variable.
pub(crate) fn daemon_variable(plugin: &PluginId, key: &str) -> Option<String> {
    if !SecretDecl::is_valid_key(key) {
        return None;
    }
    let upper = |s: &str| s.to_ascii_uppercase().replace('-', "_");
    Some(format!(
        "SMITHAGENTS_SECRET_{}__{}",
        upper(plugin.as_ref()),
        upper(key)
    ))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_daemon_variable_separates_plugin_and_key_with_a_double_underscore() {
        let id = |s: &str| -> PluginId { s.parse().unwrap() };
        assert_eq!(
            daemon_variable(&id("my-plug"), "api-key").as_deref(),
            Some("SMITHAGENTS_SECRET_MY_PLUG__API_KEY")
        );
        assert_ne!(
            daemon_variable(&id("github"), "api-token"),
            daemon_variable(&id("github-api"), "token")
        );
        for bad in ["a.b", "a b", "API", "a--b", "a-", "", "a_b"] {
            assert_eq!(daemon_variable(&id("my-plug"), bad), None, "{bad:?}");
        }
    }

    // The check warns of an `env` pointer whose variable every agent
    // inherits: one that is not `SMITHAGENTS_SECRET_…` and not the variable
    // the entry sets again.
    #[test]
    fn a_variable_is_warned_of_when_its_env_pointer_reads_a_variable_agents_inherit() {
        let env = |name: &str| SecretOrigin::Env { name: name.into() };
        let warned = Some(agent_env::INHERITED_POINTER.to_owned());
        for (name, origin, warning) in [
            ("NPM_TOKEN", env("WORK_NPM_TOKEN"), warned.clone()),
            ("CLAUDE_CODE_OAUTH_TOKEN", env("WORK_TOKEN"), warned.clone()),
            // A name that only looks like the prefix is inherited.
            ("NPM_TOKEN", env("SMITHAGENTS_SECRETS_NPM"), warned.clone()),
            ("NPM_TOKEN", env("smithagents_secret_npm"), warned.clone()),
            ("NPM_TOKEN", env("SMITHAGENTS_SECRET_WORK_NPM"), None),
            // Set again from the daemon's own variable of its name.
            ("ANTHROPIC_BASE_URL", env("ANTHROPIC_BASE_URL"), None),
            ("anthropic_base_url", env("ANTHROPIC_BASE_URL"), warned),
            (
                "NPM_TOKEN",
                SecretOrigin::Command {
                    program: "sh".into(),
                    args: 1,
                },
                None,
            ),
            (
                "GH_TOKEN",
                SecretOrigin::Provider {
                    provider: "fake-vault".into(),
                    reference: "team/github-token".into(),
                },
                None,
            ),
            ("GH_TOKEN", SecretOrigin::None, None),
        ] {
            let status = variable_status(name, origin.clone(), None);
            assert_eq!(status.warning, warning, "{name} {origin:?}");
            assert_eq!(status.origin, origin);
        }
        assert_eq!(
            agent_env::INHERITED_POINTER,
            "Agents of every daemon started from the same environment can read the variable \
             this points at. Point at a variable named SMITHAGENTS_SECRET_…, a command or a \
             provider."
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn secrets_file_refresh_runs_off_current_thread_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths {
            home: tmp.path().to_path_buf(),
        };
        paths.ensure_dirs().unwrap();
        std::fs::write(
            paths.secrets_path(),
            "[agent_env]\nDEMO = { env = \"PATH\" }\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(paths.secrets_path(), std::fs::Permissions::from_mode(0o600))
                .unwrap();
        }
        let svc = SecretsService::new(
            &paths,
            &[],
            CommandFinder::default(),
            EventBus::new(16),
            None,
        );
        let ticker = tokio::spawn(async {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            true
        });
        let overview = svc.overview().await;
        assert!(ticker.await.unwrap());
        assert_eq!(overview.agent_env.len(), 1);
    }

    // A service made without the manager's view knows of no host git is
    // given a secret for: asked directly, and in the overview's status of a
    // plugin's secret.
    #[tokio::test]
    async fn without_a_view_no_secret_names_a_host() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths {
            home: tmp.path().to_path_buf(),
        };
        let manifest = Manifest::parse(
            "id = \"keyed\"\nname = \"Keyed\"\nversion = \"0.1.0\"\ncontract = 2\n\
             host = \"in-process\"\nhosts = [\"api.git.example.com\"]\n\
             [[secrets]]\nkey = \"token\"\nlabel = \"Token\"\nhosts = [\"api.git.example.com\"]\n",
        )
        .unwrap();
        let plugin = LoadedPlugin {
            manifest,
            origin: Origin::Builtin,
            backend: Err("never run".into()),
            icons: Vec::new(),
            notes: Vec::new(),
        };
        let svc = SecretsService::new(
            &paths,
            &[plugin],
            CommandFinder::default(),
            EventBus::new(16),
            None,
        );
        assert_eq!(svc.inner.git_hosts("keyed", "token"), Vec::<String>::new());
        let overview = svc.overview().await;
        let secrets = &overview.plugins[0].secrets;
        assert_eq!(secrets.len(), 1);
        assert!(secrets[0].git_hosts.is_empty());
    }
}
