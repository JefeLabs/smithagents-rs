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
//! What the last resolution of each secret found (its origin, state and
//! sentence) is kept in memory for the overview, and a change of it is
//! published as `secrets_updated`, which carries nothing.

mod file;
mod pointer;
mod provider;
mod resolve;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures::stream::{self, StreamExt};
use smithagents_core::event::EventKind;
use smithagents_core::secrets::{
    PluginSecrets, PointerInput, SecretOrigin, SecretState, SecretStatus, SecretsOverview,
    UnusedEntry,
};
use smithagents_plugin_host::{
    CommandFinder, Secret, SecretError, SecretSource, Unresolved, NOTHING_CONFIGURED,
};
use smithagents_plugin_protocol::{Manifest, PluginId, SecretDecl};
use tokio::sync::watch;

use self::file::{
    shown, write_entry, Edit, Entries, FileRead, SecretsFile, Unusable, WriteError, AGENT_ENV,
};
/// The `PUT` route's `invalid_pointer` sentence for a command pointer, which
/// the app never sets.
pub(crate) use self::pointer::COMMAND_BY_HAND;
use self::pointer::{Pointer, PROVIDER_OWN_SECRET};
use self::provider::Provider;
use self::resolve::{Memory, Outcome, Source};
use crate::events::EventBus;
use crate::paths::Paths;
use crate::plugins::{LoadedPlugin, Origin, PluginsView};

/// How many of a check's secrets are resolved at once.
const CHECKED_AT_ONCE: usize = 4;

/// What a check resolves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckScope {
    /// Every secret every loaded plugin declares.
    All,
    /// The secrets the plugin with this id declares.
    Plugin(String),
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
}

/// The daemon's secrets: what each plugin declares, where each points, its
/// last state, and the edits the app asks for. Cheap to clone; every clone
/// is the same service.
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
    /// The manager's view, once the daemon has given it
    /// ([`SecretsService::connect`]).
    view: watch::Sender<Option<PluginsView>>,
    /// The file as it was last read. Its lock is held only to read the file
    /// again (which never blocks: see [`SecretsFile::refresh`]) and to look
    /// at what was read, never across an `.await`.
    file: Mutex<SecretsFile>,
    /// What commands answered, per source.
    memory: Memory,
    /// What the last resolution of each `(plugin, key)` found. Never held
    /// across an `.await`.
    found: Mutex<HashMap<(String, String), Found>>,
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

/// What the last resolution of a plugin's secret found, and when.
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

/// How a plugin's secret is resolved under the file as it was read.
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
    ) -> SecretsService {
        let mut kept = BTreeMap::new();
        for loaded in plugins {
            kept.entry(loaded.manifest.id.to_string())
                .or_insert_with(|| Plugin::new(loaded));
        }
        SecretsService {
            inner: Arc::new(Inner {
                path: paths.secrets_path(),
                home: paths.home.clone(),
                plugins: kept,
                finder: finder.clone(),
                view: watch::Sender::new(None),
                file: Mutex::new(SecretsFile::new(paths.secrets_path())),
                memory: Memory::new(finder),
                found: Mutex::default(),
                tickets: AtomicU64::new(0),
                bus,
                checking: tokio::sync::Mutex::new(()),
                checks_begun: AtomicU64::new(0),
                writing: Arc::new(tokio::sync::Mutex::new(())),
            }),
        }
    }

    /// Given once, right after the manager starts: the service asks the
    /// manager through this view only, and never keeps it alive. Until then
    /// a provider's resolution waits, for at most 10 s on tokio's clock,
    /// and is then answered as its provider being turned off; the overview
    /// shows every provider as turned off.
    pub fn connect(&self, plugins: PluginsView) {
        self.inner.view.send_replace(Some(plugins));
    }

    /// Runs nothing (it reads the file when it has changed).
    pub async fn overview(&self) -> SecretsOverview {
        self.inner.overview()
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
    pub async fn check(&self, scope: CheckScope) -> Result<SecretsOverview, SecretsError> {
        let inner = &*self.inner;
        let plugins: Vec<&Plugin> = match &scope {
            CheckScope::All => inner.plugins.values().collect(),
            CheckScope::Plugin(id) => {
                vec![inner.plugins.get(id).ok_or(SecretsError::UnknownPlugin)?]
            }
        };
        let asked = inner.checks_begun.load(Ordering::SeqCst);
        let turn = inner.checking.lock().await;
        match scope {
            CheckScope::All => {
                if inner.checks_begun.load(Ordering::SeqCst) != asked {
                    return Ok(inner.overview());
                }
                inner.checks_begun.fetch_add(1, Ordering::SeqCst);
                inner.memory.drop_all();
            }
            CheckScope::Plugin(_) => plugins.iter().for_each(|plugin| inner.forget(&plugin.id)),
        }
        // Made here, run below: a future does nothing until it is polled.
        // Each answers its plugin's place in `plugins` and whether the
        // secret resolved; the value is dropped at once.
        let shared = &self.inner;
        let resolutions: Vec<_> = plugins
            .iter()
            .enumerate()
            .flat_map(|(at, plugin)| {
                plugin.secrets.iter().map(move |decl| async move {
                    (at, shared.resolve(plugin, decl).await.1.is_ok())
                })
            })
            .collect();
        let mut resolved = vec![true; plugins.len()];
        stream::iter(resolutions)
            .buffer_unordered(CHECKED_AT_ONCE)
            .for_each(|(at, ok)| {
                resolved[at] &= ok;
                std::future::ready(())
            })
            .await;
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
        Ok(inner.overview())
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
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            secrets: manifest
                .secrets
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
        .commands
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
    /// `unchecked`.
    fn status(&self, origin: SecretOrigin, shown: Option<&Found>) -> SecretStatus {
        SecretStatus {
            key: self.key.clone(),
            label: self.label.clone(),
            help: self.help.clone(),
            origin,
            state: shown.map_or(SecretState::Unchecked, |found| found.state),
            message: shown.and_then(|found| found.sentence.clone()),
            checked_at: shown.map(|found| found.at),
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
    /// is read again, and every memory dropped before the lock is let go, so
    /// no entry of the new file is followed to an answer remembered under
    /// the old one; the change is then published.
    fn with_file<T>(&self, f: impl FnOnce(&SecretsFile) -> T) -> T {
        let (changed, out) = {
            let mut file = lock(&self.file);
            let changed = file.refresh();
            if changed {
                self.memory.drop_all();
            }
            (changed, f(&file))
        };
        if changed {
            self.publish();
        }
        out
    }

    /// After the service wrote the file: it is read again, every memory is
    /// dropped and the write is published, also when the write was the
    /// first sight of the file.
    fn written(&self) {
        {
            let mut file = lock(&self.file);
            file.refresh();
            self.memory.drop_all();
        }
        self.publish();
    }

    fn publish(&self) {
        self.bus.publish(EventKind::SecretsUpdated {});
    }

    /// Resolves a declared secret by the order, records what it found, and
    /// answers its status and its value or sentence. A failure is logged by
    /// plugin, key, state and what [`resolve::logged`] gives, which never
    /// holds text from `secrets.toml` (while the file cannot be used, its
    /// reason's class). Takes the service's own handle, which a provider's
    /// resolution resolves the provider's own secrets with.
    async fn resolve(
        self: &Arc<Self>,
        plugin: &Plugin,
        decl: &Declared,
    ) -> (SecretStatus, Result<Secret, Unresolved>) {
        let (ticket, plan) = self.with_file(|file| {
            let ticket = self.tickets.fetch_add(1, Ordering::Relaxed);
            (ticket, plan(file.current(), plugin, decl))
        });
        let by_the_file = matches!(plan, Plan::Unusable { .. });
        let (source, outcome) = match plan {
            Plan::Unusable { source, unusable } => (
                source,
                Outcome::logged_as(
                    SecretState::Failed,
                    unusable.sentence(),
                    unusable.logged().to_owned(),
                ),
            ),
            Plan::Nothing => (
                None,
                Outcome::missing(SecretState::NotSet, NOTHING_CONFIGURED),
            ),
            Plan::Follow(source) => {
                let outcome = self.follow(plugin, &source).await;
                (Some(source), outcome)
            }
        };
        let (state, answer) = match outcome {
            Outcome::Value(secret) => (SecretState::Ok, Ok(secret)),
            Outcome::Missing {
                state,
                sentence,
                log,
            } => {
                let logged = resolve::logged(source.as_ref(), state, &sentence, log.as_deref());
                tracing::warn!(
                    plugin = %plugin.id,
                    key = %decl.key,
                    state = %state.name(),
                    "a secret did not resolve: {logged}"
                );
                (state, Err(Unresolved(sentence)))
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
        let status = decl.status(origin_of(found.source.as_ref()), Some(&found));
        self.record(plugin, decl, found);
        (status, answer)
    }

    /// The outcome of `source`, from which `plugin`'s secret is taken. A
    /// variable or a command is the memory's to follow. A provider pointer
    /// is followed here:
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
    async fn follow(self: &Arc<Self>, plugin: &Plugin, source: &Source) -> Outcome {
        let Source::File(Pointer::Provider {
            provider,
            reference,
        }) = source
        else {
            return self.memory.follow(source).await;
        };
        if plugin.provider.is_some() {
            return provider::own_secret();
        }
        let Some((known, _)) = self.provider(provider) else {
            return provider::unknown(provider);
        };
        // Before `connect`, the resolution below waits for it.
        let view = self.view.borrow().clone();
        if view.is_some_and(|view| !view.commands_usable(provider.as_ref())) {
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

    /// Keeps `found` as the secret's last state, unless a resolution that
    /// began later has recorded already (one that took a memory before a
    /// drop can end after a newer one), and publishes when the state or the
    /// sentence the overview showed for its source changed: what was found
    /// under another source showed as `unchecked`, which no resolution finds.
    fn record(&self, plugin: &Plugin, decl: &Declared, found: Found) {
        let changed = {
            let mut all = lock(&self.found);
            let key = (plugin.id.to_string(), decl.key.clone());
            let was = all.get(&key);
            if was.is_some_and(|was| was.ticket > found.ticket) {
                return;
            }
            let same = was.is_some_and(|was| {
                was.source == found.source
                    && was.state == found.state
                    && was.sentence == found.sentence
                    && was.by_the_file == found.by_the_file
            });
            all.insert(key, found);
            !same
        };
        if changed {
            self.publish();
        }
    }

    fn forget(&self, plugin: &PluginId) {
        let mut sources: Vec<Source> = self
            .plugins
            .get(plugin.as_ref())
            .into_iter()
            .flat_map(|known| known.secrets.iter().filter_map(|decl| decl.command.clone()))
            .collect();
        if let FileRead::Read(entries) = lock(&self.file).current() {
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
        let Some(view) = self.view.borrow().clone() else {
            return;
        };
        for plugin in plugins {
            view.renew_held(plugin.as_ref()).await;
        }
    }

    fn overview(&self) -> SecretsOverview {
        let (file, unusable, sources, unused) = self.with_file(|file| {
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
            (file.status(), unusable, sources, self.unused(read))
        });
        // Asks the manager, holding none of the service's locks.
        let providers = self
            .plugins
            .values()
            .filter_map(|plugin| Some(provider::info(self, plugin, plugin.provider.as_ref()?)))
            .collect();
        let found = lock(&self.found);
        let plugins = self
            .plugins
            .values()
            .zip(sources)
            .filter(|(plugin, _)| !plugin.secrets.is_empty())
            .map(|(plugin, sources)| PluginSecrets {
                plugin_id: plugin.id.to_string(),
                name: plugin.name.clone(),
                secrets: plugin
                    .secrets
                    .iter()
                    .zip(sources)
                    .map(|(decl, source)| {
                        let key = (plugin.id.to_string(), decl.key.clone());
                        let shown = found
                            .get(&key)
                            .filter(|found| found.shown(source.as_ref(), unusable.as_deref()));
                        decl.status(origin_of(source.as_ref()), shown)
                    })
                    .collect(),
            })
            .collect();
        SecretsOverview {
            file,
            providers,
            plugins,
            // Nothing resolves `[agent_env]` yet, so no variable is listed.
            agent_env: Vec::new(),
            unused,
        }
    }

    /// The file's entries whose table is no loaded plugin or whose key that
    /// plugin does not declare, by name as a sentence shows it. None while
    /// the file cannot be used. `[agent_env]` is no plugin's table: its
    /// entries are the agent's environment, never unused.
    fn unused(&self, read: &FileRead) -> Vec<UnusedEntry> {
        let FileRead::Read(entries) = read else {
            return Vec::new();
        };
        let mut unused: Vec<UnusedEntry> = entries
            .keys()
            .filter(|(table, key)| {
                table != AGENT_ENV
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
    /// blocking thread, then reads the file again. A refusal names the file's
    /// sentence, or logs the error's kind only.
    async fn write(&self, table: &str, key: &str, change: Change) -> Result<(), SecretsError> {
        let turn = self.writing.clone().lock_owned().await;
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
                self.written();
                Ok(())
            }
            Ok(Ok(false)) => Ok(()),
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
}
