//! The sandbox tools of this runtime: each honoured provider's last answer,
//! kept, and whether anything wants it. A tool is run from `check` (only the
//! ones wanted) and from `ready` (whether wanted or not), never from a read
//! of the status, and never at the daemon's start. The lookup and the
//! machine decide four of the states before the tool runs; the tool's own
//! adapter decides the rest. No log line and no `Debug` of this module holds
//! a path, a version or anything a tool printed.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use smithagents_core::agent::Isolation;
use smithagents_core::sandbox::{self, SandboxKind, SandboxState, SandboxStatus};
use smithagents_plugin_host::CommandOverride;
use tokio::time::Instant;

use super::lookup::{SandboxFile, SandboxLookup};
use super::machine::Machine;
use super::{SandboxAdapter, SandboxAdapters, SandboxCode, SandboxRefusal, ToolAnswer};
use crate::plugins::{IsolationProvider, PluginManager};
use crate::programs::{REFUSES_FOR, USABLE_FOR};
use crate::store::Store;

/// How long a tool's check may take before it is held as `unknown`.
pub const SANDBOX_CHECK_FOR: Duration = Duration::from_secs(10);

/// How long a tool's start sweep may take before it is dropped.
pub const SANDBOX_SWEEP_FOR: Duration = Duration::from_secs(120);

/// Held by the daemon's start sweep: every path that prepares, starts or
/// removes a sandbox waits in [`SandboxService::after_sweep`] until it is
/// dropped.
#[must_use]
pub struct SandboxSweepGate(tokio::sync::watch::Sender<bool>);

impl Drop for SandboxSweepGate {
    fn drop(&mut self) {
        self.0.send_replace(false);
    }
}

impl fmt::Debug for SandboxSweepGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SandboxSweepGate").finish()
    }
}

/// What a sandbox service is built over.
pub struct SandboxConfig {
    /// The adapters this build has.
    pub adapters: SandboxAdapters,
    /// The folders a tool is looked for in.
    pub dirs: Vec<PathBuf>,
    /// A flag's file or name per kind (`--box-bin`, `--sbx-bin`); none in a
    /// daemon that has no such flag.
    pub flags: BTreeMap<SandboxKind, CommandOverride>,
    /// The guard is on: only a flag finds a tool.
    pub guarded: bool,
    /// What this runtime is.
    pub machine: Machine,
    /// The home folder a record's paths are written `~` under: the daemon's
    /// `HOME` at its start; a test gives `/path/to/home`, never the real one.
    pub home: Option<PathBuf>,
}

/// A tool's answer and the time it was taken, on the clock the plugin
/// manager's command checks age on, so one `tokio::time::advance` moves both.
#[derive(Clone)]
struct Held {
    at: Instant,
    status: SandboxStatus,
    /// The file that was found, when one was.
    file: Option<PathBuf>,
}

/// One honoured provider, with where its tool is looked for.
struct Tool {
    provider: IsolationProvider,
    adapter: Arc<dyn SandboxAdapter>,
    lookup: SandboxLookup,
    /// Held while a check that is wanted for a reading runs: a second
    /// reading waits for it and takes its answer.
    checking: tokio::sync::Mutex<()>,
}

struct Inner {
    machine: Machine,
    home: Option<PathBuf>,
    adapters: SandboxAdapters,
    /// The honoured providers that have an adapter, in kind order.
    tools: Vec<Tool>,
    plugins: PluginManager,
    store: Store,
    held: Mutex<BTreeMap<SandboxKind, Held>>,
    /// The state each tool's last check found, for the log's level.
    last: Mutex<BTreeMap<SandboxKind, SandboxState>>,
    /// Raised while the start sweep runs.
    sweeping: tokio::sync::watch::Sender<bool>,
}

/// Each tool's held answer, and the adapters. Cheap to clone. `Debug` prints
/// no path.
#[derive(Clone)]
pub struct SandboxService {
    inner: Arc<Inner>,
}

impl fmt::Debug for SandboxService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kinds: Vec<_> = self.inner.tools.iter().map(|t| t.provider.kind).collect();
        f.debug_struct("SandboxService")
            .field("tools", &kinds)
            .finish_non_exhaustive()
    }
}

/// A tool that answered ready, as [`SandboxService::ready`] gives it.
/// `Debug` prints the kind only.
#[derive(Clone)]
pub struct ReadySandbox {
    pub provider: IsolationProvider,
    pub adapter: Arc<dyn SandboxAdapter>,
    pub file: PathBuf,
}

impl fmt::Debug for ReadySandbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadySandbox")
            .field("kind", &self.provider.kind)
            .finish_non_exhaustive()
    }
}

/// `LABEL is not available on this runtime.`
pub fn not_provided(kind: SandboxKind) -> String {
    format!("{} is not available on this runtime.", kind.label())
}

/// `LABEL could not be checked. Press Check.`: the tool was found and asked,
/// and its answer decides nothing.
pub fn could_not_be_checked(kind: SandboxKind) -> String {
    format!("{} could not be checked. Press Check.", kind.label())
}

/// `LABEL is turned off in Plugins.`
pub fn turned_off(kind: SandboxKind) -> String {
    format!("{} is turned off in Plugins.", kind.label())
}

/// `LABEL does not guard a WORD agent here. Choose no sandbox.`
pub fn does_not_guard(kind: SandboxKind, isolation: Isolation) -> String {
    format!(
        "{} does not guard a {} agent here. Choose no sandbox.",
        kind.label(),
        isolation.word()
    )
}

fn unavailable(sentence: String) -> SandboxRefusal {
    SandboxRefusal {
        code: SandboxCode::Unavailable,
        sentence,
    }
}

/// What a tool's status says before anything is known of it.
fn unknown(kind: SandboxKind) -> SandboxStatus {
    SandboxStatus {
        provider: kind,
        state: SandboxState::Unknown,
        version: None,
        path: None,
        sentence: None,
        warnings: Vec::new(),
    }
}

/// A status decided before the tool runs.
fn decided(kind: SandboxKind, state: SandboxState, sentence: String) -> Held {
    Held {
        at: Instant::now(),
        status: SandboxStatus {
            state,
            sentence: Some(sentence),
            ..unknown(kind)
        },
        file: None,
    }
}

impl SandboxService {
    /// The service over the providers `plugins` honours that `config` has an
    /// adapter for.
    pub fn new(config: SandboxConfig, plugins: PluginManager, store: Store) -> SandboxService {
        let mut providers = plugins.isolation_providers();
        providers.sort_by_key(|provider| provider.kind);
        let tools = providers
            .into_iter()
            .filter_map(|provider| {
                let adapter = config.adapters.get(provider.kind)?;
                let lookup = SandboxLookup::new(
                    &provider.command().name,
                    config.dirs.clone(),
                    config.flags.get(&provider.kind).cloned(),
                    config.guarded,
                );
                Some(Tool {
                    provider,
                    adapter,
                    lookup,
                    checking: tokio::sync::Mutex::new(()),
                })
            })
            .collect();
        SandboxService {
            inner: Arc::new(Inner {
                machine: config.machine,
                home: config.home,
                adapters: config.adapters,
                tools,
                plugins,
                store,
                held: Mutex::default(),
                last: Mutex::default(),
                sweeping: tokio::sync::watch::channel(false).0,
            }),
        }
    }

    /// Raises the start sweep's gate; every path that prepares, starts or
    /// removes a sandbox waits in [`Self::after_sweep`] until the gate is
    /// dropped. One sweep runs at a time: a second gate shares the flag, so
    /// the first one dropped releases both.
    pub fn begin_sweep(&self) -> SandboxSweepGate {
        self.inner.sweeping.send_replace(true);
        SandboxSweepGate(self.inner.sweeping.clone())
    }

    /// Answers at once when no sweep is held, else when its gate drops.
    pub async fn after_sweep(&self) {
        let mut gate = self.inner.sweeping.subscribe();
        // The sender lives in `self`: the wait cannot fail.
        let _ = gate.wait_for(|held| !*held).await;
    }

    /// One entry per honoured provider, in kind order: the held answer, else
    /// `unknown`; a turned-off one always `unknown`. Runs nothing.
    pub fn status(&self) -> Vec<SandboxStatus> {
        self.inner
            .tools
            .iter()
            .map(|tool| self.status_of(tool))
            .collect()
    }

    fn status_of(&self, tool: &Tool) -> SandboxStatus {
        let kind = tool.provider.kind;
        if self.turned_off(tool) {
            return unknown(kind);
        }
        self.held(kind)
            .map_or_else(|| unknown(kind), |held| held.status)
    }

    /// Checks each wanted and enabled provider (a stored default of its kind,
    /// or an open agent in it); the others as [`Self::status`] gives them.
    pub async fn check(&self) -> Vec<SandboxStatus> {
        let mut statuses = Vec::with_capacity(self.inner.tools.len());
        for tool in &self.inner.tools {
            let kind = tool.provider.kind;
            if !self.turned_off(tool) && self.wanted(kind).await {
                // A press that waits on a check already running takes its
                // answer, when it was taken after the press.
                let pressed = Instant::now();
                let _alone = tool.checking.lock().await;
                let held = match self.held(kind).filter(|held| held.at >= pressed) {
                    Some(held) => held,
                    None => self.run_check(tool).await,
                };
                statuses.push(held.status);
            } else {
                statuses.push(self.status_of(tool));
            }
        }
        statuses
    }

    /// The provider of `kind`, honoured, with its adapter: else the refusal
    /// that the tool is not available on this runtime.
    ///
    /// # Errors
    ///
    /// `sandbox_unavailable` when no honoured plugin provides `kind` with an
    /// adapter this build has.
    pub fn provided(
        &self,
        kind: SandboxKind,
    ) -> Result<(IsolationProvider, Arc<dyn SandboxAdapter>), SandboxRefusal> {
        self.tool(kind)
            .map(|tool| (tool.provider.clone(), Arc::clone(&tool.adapter)))
            .ok_or_else(|| unavailable(not_provided(kind)))
    }

    /// `kind` ready, from an answer younger than [`USABLE_FOR`], else from a
    /// check now; a not-ready answer younger than [`REFUSES_FOR`] refuses
    /// without a check. A ready answer whose file the lookup no longer finds
    /// is not used. Two readings that meet a stale answer at once run one
    /// check: the second waits for the first and takes its answer. Runs
    /// whether the tool is wanted or not.
    ///
    /// # Errors
    ///
    /// `sandbox_unavailable`: the tool is not provided (`LABEL is not
    /// available on this runtime.`), is turned off (`LABEL is turned off in
    /// Plugins.`), or is not ready (the state's sentence).
    pub async fn ready(&self, kind: SandboxKind) -> Result<ReadySandbox, SandboxRefusal> {
        let tool = self
            .tool(kind)
            .ok_or_else(|| unavailable(not_provided(kind)))?;
        if self.turned_off(tool) {
            return Err(unavailable(turned_off(kind)));
        }
        let held = match self.young(tool) {
            Some(held) => held,
            None => {
                let _alone = tool.checking.lock().await;
                match self.young(tool) {
                    Some(held) => held,
                    None => self.run_check(tool).await,
                }
            }
        };
        match (held.status.state, held.file) {
            (SandboxState::Ready, Some(file)) => Ok(ReadySandbox {
                provider: tool.provider.clone(),
                adapter: Arc::clone(&tool.adapter),
                file,
            }),
            _ => Err(unavailable(
                held.status
                    .sentence
                    .unwrap_or_else(|| could_not_be_checked(kind)),
            )),
        }
    }

    /// The held answer of `tool` when it may still be used: a ready one
    /// younger than [`USABLE_FOR`] whose file the lookup still finds, or a
    /// not-ready one younger than [`REFUSES_FOR`].
    fn young(&self, tool: &Tool) -> Option<Held> {
        self.held(tool.provider.kind).filter(|held| {
            let ready = held.status.state == SandboxState::Ready;
            let limit = if ready { USABLE_FOR } else { REFUSES_FOR };
            let there = !ready || matches!(tool.lookup.file(), SandboxFile::Found { .. });
            there && held.at.elapsed() < limit
        })
    }

    /// The tool's file as the lookup finds it now: none when the tool is not
    /// provided, is turned off or has no file. Runs nothing.
    pub fn tool_file(&self, kind: SandboxKind) -> Option<PathBuf> {
        let tool = self.tool(kind)?;
        if self.turned_off(tool) {
            return None;
        }
        match tool.lookup.file() {
            SandboxFile::Found { path, .. } => Some(path),
            SandboxFile::FlagUnusable(_) | SandboxFile::NotFound | SandboxFile::Guarded => None,
        }
    }

    /// The adapters this build has.
    pub fn adapters(&self) -> &SandboxAdapters {
        &self.inner.adapters
    }

    /// The home folder a record's paths are written `~` under.
    pub fn home(&self) -> Option<&Path> {
        self.inner.home.as_deref()
    }

    fn tool(&self, kind: SandboxKind) -> Option<&Tool> {
        self.inner
            .tools
            .iter()
            .find(|tool| tool.provider.kind == kind)
    }

    fn held(&self, kind: SandboxKind) -> Option<Held> {
        let held = self
            .inner
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        held.get(&kind).cloned()
    }

    /// Whether the plugin that provides `tool` is turned off.
    fn turned_off(&self, tool: &Tool) -> bool {
        self.inner.plugins.view().disabled(&tool.provider.plugin_id)
    }

    /// Whether the stored default sandbox is `kind` or an open agent is in it.
    async fn wanted(&self, kind: SandboxKind) -> bool {
        let store = &self.inner.store;
        let (defaults, open) =
            tokio::join!(store.agent_defaults(), store.has_open_sandboxed_agent(kind));
        match (defaults, open) {
            (Ok(defaults), Ok(open)) => defaults.isolation.sandbox.default == Some(kind) || open,
            _ => {
                // The error is not logged: it can hold text from the store.
                tracing::warn!("a sandbox tool's need could not be read from the store");
                false
            }
        }
    }

    /// Checks the tool, keeps and logs its answer.
    async fn run_check(&self, tool: &Tool) -> Held {
        let held = self.answer(tool).await;
        let kind = tool.provider.kind;
        let state = held.status.state;
        self.inner
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(kind, held.clone());
        let last = self
            .inner
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(kind, state);
        if last == Some(state) {
            tracing::debug!(provider = %kind.word(), state = %state.word(), "sandbox tool checked");
        } else {
            tracing::info!(provider = %kind.word(), state = %state.word(), "sandbox tool checked");
        }
        held
    }

    /// What is known of the tool now: the lookup and the machine first, which
    /// run nothing; then the adapter's check of the file.
    async fn answer(&self, tool: &Tool) -> Held {
        let kind = tool.provider.kind;
        let file = match tool.lookup.file() {
            SandboxFile::FlagUnusable(file) => {
                let sentence = sandbox::file_unusable(kind, &file.to_string_lossy());
                return decided(kind, SandboxState::FileUnusable, sentence);
            }
            SandboxFile::Guarded => {
                let sentence = sandbox::GUARDED.to_owned();
                return decided(kind, SandboxState::Guarded, sentence);
            }
            SandboxFile::NotFound => {
                let sentence = sandbox::not_installed(kind).to_owned();
                return decided(kind, SandboxState::NotInstalled, sentence);
            }
            SandboxFile::Found { path, .. } => path,
        };
        if !self.inner.machine.runs(kind) {
            let machine = self.inner.machine.said(kind);
            let sentence = sandbox::unsupported_machine(kind, &machine);
            return decided(kind, SandboxState::UnsupportedMachine, sentence);
        }
        match tokio::time::timeout(SANDBOX_CHECK_FOR, tool.adapter.check(&file)).await {
            Ok(answer) => held_from(tool, answer, file),
            Err(_elapsed) => {
                tracing::debug!(provider = %kind.word(), "sandbox tool check did not answer in time");
                decided(kind, SandboxState::Unknown, could_not_be_checked(kind))
            }
        }
    }
}

/// The daemon's start, holding `gate` until done: for each tool that is not
/// turned off and whose file the lookup finds, the tool sweeps what closed
/// agents and earlier turns left, keeping the open agents of its kind. A
/// tool whose open agents cannot be read is skipped (a sweep with nothing
/// kept would remove them); one that does not end in [`SANDBOX_SWEEP_FOR`] is
/// dropped. Nothing logged holds a path or what a store or tool said.
pub async fn sweep_sandboxes_at_start(
    service: SandboxService,
    store: Store,
    gate: SandboxSweepGate,
) {
    let _gate = gate;
    for tool in &service.inner.tools {
        let kind = tool.provider.kind;
        let SandboxFile::Found { path: file, .. } = tool.lookup.file() else {
            continue;
        };
        if service.turned_off(tool) {
            continue;
        }
        let Ok(keep) = store.open_sandboxed_agent_ids(kind).await else {
            // The error is not logged: it can hold text from the store.
            tracing::warn!(provider = %kind.word(), "a sandbox tool's open agents could not be read; its sweep did not run");
            continue;
        };
        if tokio::time::timeout(SANDBOX_SWEEP_FOR, tool.adapter.sweep(&file, &keep))
            .await
            .is_err()
        {
            tracing::warn!(provider = %kind.word(), "a sandbox tool's sweep did not end in time");
        }
    }
}

/// Whether a ready answer's version is below the provider's `min_version`;
/// a version that is missing or does not parse is never below it.
fn below_the_minimum(tool: &Tool, version: Option<&str>) -> bool {
    let minimum = tool.provider.command().min_version.as_ref();
    let version = version.and_then(|v| semver::Version::parse(v).ok());
    matches!((version, minimum), (Some(version), Some(minimum)) if version < *minimum)
}

/// The tool's answer as a held status. An answer that is a state the lookup
/// and the machine decide, or `unknown`, is held as `unknown` (no adapter
/// gives one); `too_old` (an answer's own, or a ready one below the
/// provider's `min_version`) is given its sentence from the answer's version
/// and the provider's `min_version`, whichever of them is known.
fn held_from(tool: &Tool, answer: ToolAnswer, file: PathBuf) -> Held {
    let kind = tool.provider.kind;
    let minimum = tool
        .provider
        .command()
        .min_version
        .as_ref()
        .map(ToString::to_string);
    let reported = if answer.state == SandboxState::Ready
        && below_the_minimum(tool, answer.version.as_deref())
    {
        SandboxState::TooOld
    } else {
        answer.state
    };
    let (state, sentence) = match (reported, answer.version.as_deref(), minimum) {
        (SandboxState::Ready, _, _) => (SandboxState::Ready, None),
        (SandboxState::TooOld, version, minimum) => {
            let sentence = sandbox::too_old(kind, version, minimum.as_deref());
            (SandboxState::TooOld, Some(sentence))
        }
        (SandboxState::NotSignedIn, _, _) => {
            let sentence = sandbox::NOT_SIGNED_IN.to_owned();
            (SandboxState::NotSignedIn, Some(sentence))
        }
        (SandboxState::NeedsPolicy, _, _) => {
            let sentence = sandbox::NEEDS_POLICY.to_owned();
            (SandboxState::NeedsPolicy, Some(sentence))
        }
        _ => {
            tracing::debug!(provider = %kind.word(), "a sandbox adapter answered a state it does not decide");
            (SandboxState::Unknown, None)
        }
    };
    Held {
        at: Instant::now(),
        status: SandboxStatus {
            provider: kind,
            state,
            version: answer.version,
            path: Some(file.to_string_lossy().into_owned()),
            sentence,
            warnings: answer.warnings,
        },
        file: Some(file),
    }
}
