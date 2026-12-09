//! The container engine of this daemon: the answer of its last check, kept,
//! and whether anything wants it. `docker` is run from `check` (only when
//! wanted) and from `ready` (plan 2's first container agent), never from a
//! read of the status. At the daemon's start it runs no check: only the
//! sweep (`ps`, `volume ls` and what they find), and only when wanted.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use smithagents_core::agent::Isolation;
use smithagents_core::ids::AgentId;
use smithagents_core::program::{ContainerEngineStatus, EngineState, ImageState, ImageStatus};

use tokio_util::sync::CancellationToken;

use super::call::{call, call_with_input, CallFailed, Called, Input, CALL_TIMEOUT, REMOVE_TIMEOUT};
use super::check::{check_engine, EngineAnswer, BUILT_IMAGE, CHECK_TIMEOUT, OUTPUT_MAX};
use super::container::{
    home_label, id12_of, ps_args, rm_args, volume_ls_args, volume_rm_args, ContainerNames, InFlight,
};
use super::guard::ContainerGuard;
use super::image::{
    build_args, build_failed, BUILD_LINE_MAX, BUILD_NOT_IN_TIME, BUILD_SAID_NOTHING, BUILD_TIMEOUT,
    DOCKERFILE,
};
use super::lookup::{EngineFile, EngineLookup};
use crate::programs::{REFUSES_FOR, USABLE_FOR};
use crate::store::{ContainerAgentIds, Store, StoreError};

/// The container engine of this daemon: the answer of its last check, kept,
/// and whether anything wants it (an open container agent, or `container`
/// the default isolation). Runs `docker` only from `check` and `ready`, and
/// `check` only when it is wanted. `Debug` prints no path.
#[derive(Clone)]
pub struct ContainerEngine {
    inner: Arc<Inner>,
}

struct Inner {
    lookup: EngineLookup,
    store: Store,
    timeout: Duration,
    wanted: AtomicBool,
    held: Mutex<Option<(Instant, EngineAnswer)>>,
    last_state: Mutex<Option<EngineState>>,
    /// One check at a time.
    checking: tokio::sync::Mutex<()>,
    /// The containers this daemon has running, for the guard and the stop.
    in_flight: InFlight,
    /// The image's build, laid over the held answer by [`ContainerEngine::status`].
    build: Mutex<BuildState>,
}

/// Where the built image's build is. Holds a line the engine printed, so it
/// has no `Debug`.
enum BuildState {
    Idle,
    Building,
    /// The image's sentence.
    Failed(String),
}

/// How a build ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildEnd {
    Built,
    /// The engine exited with a failure.
    Failed,
    /// [`BUILD_TIMEOUT`] passed first.
    NotInTime,
    /// The engine could not be started.
    NotStarted,
    /// The daemon's stop (the caller's token) ended it.
    Cancelled,
}

impl BuildEnd {
    /// The word the daemon's log carries.
    pub fn word(self) -> &'static str {
        match self {
            BuildEnd::Built => "built",
            BuildEnd::Failed => "failed",
            BuildEnd::NotInTime => "not_in_time",
            BuildEnd::NotStarted => "not_started",
            BuildEnd::Cancelled => "cancelled",
        }
    }
}

/// The right to run the one build. When it is dropped while the state is still
/// `Building` (a build that panics, is cancelled or never started), the state
/// goes back to `Idle`, so `building` never outlives its build. A ticket taken
/// from `Failed` and dropped unused or cancelled also goes to `Idle`, and the
/// earlier failure's sentence is gone: a cancel is not a failure.
#[must_use]
pub struct BuildTicket {
    engine: ContainerEngine,
}

impl BuildTicket {
    /// The build failed: the image says `sentence` until the next build.
    fn fail(&self, sentence: String) {
        *self.engine.build_state() = BuildState::Failed(sentence);
    }
}

impl Drop for BuildTicket {
    fn drop(&mut self) {
        let mut state = self.engine.build_state();
        if matches!(*state, BuildState::Building) {
            *state = BuildState::Idle;
        }
    }
}

/// The engine, ready: what plan 2 runs. `Debug` prints no path.
#[derive(Clone, PartialEq, Eq)]
pub struct ReadyEngine {
    pub file: PathBuf,
    pub version: String,
    pub image: ImageStatus,
}

impl std::fmt::Debug for ReadyEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadyEngine")
            .field("file", &format_args!("Some(..)"))
            .field("version", &self.version)
            .field("image", &self.image)
            .finish()
    }
}

impl std::fmt::Debug for ContainerEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainerEngine")
            .field("lookup", &self.inner.lookup)
            .field("wanted", &self.inner.wanted.load(Ordering::Relaxed))
            .finish()
    }
}

impl ContainerEngine {
    /// Each run at most [`CHECK_TIMEOUT`].
    pub fn new(lookup: EngineLookup, store: Store) -> ContainerEngine {
        ContainerEngine::with_timeout(lookup, store, CHECK_TIMEOUT)
    }

    /// Each run at most `timeout` (tests).
    pub fn with_timeout(lookup: EngineLookup, store: Store, timeout: Duration) -> ContainerEngine {
        ContainerEngine {
            inner: Arc::new(Inner {
                lookup,
                store,
                timeout,
                wanted: AtomicBool::new(false),
                held: Mutex::new(None),
                last_state: Mutex::new(None),
                checking: tokio::sync::Mutex::new(()),
                in_flight: InFlight::default(),
                build: Mutex::new(BuildState::Idle),
            }),
        }
    }

    /// The containers this daemon has running (a handle to the one set).
    pub fn in_flight(&self) -> InFlight {
        self.inner.in_flight.clone()
    }

    /// One one-shot container `name`, under a [`ContainerGuard`]: in the
    /// in-flight set while it runs. When its time runs out, [`call`] has
    /// killed its group and this awaits `guard.remove()` before it answers;
    /// when the future is dropped, the guard's `Drop` removes it; when it
    /// ends, the guard is disarmed (`--rm` removed it).
    ///
    /// # Errors
    ///
    /// As [`call`].
    pub async fn one_shot(
        &self,
        file: &Path,
        cwd: &Path,
        name: &str,
        args: &[String],
        values: &[(OsString, OsString)],
        timeout: Duration,
    ) -> Result<Called, CallFailed> {
        self.inner.in_flight.before_start(name).await;
        let guard = ContainerGuard::arm(&self.inner.in_flight, file, name);
        let snapshot: Vec<_> = std::env::vars_os().collect();
        let answer = call(file, cwd, args, values, timeout, &snapshot).await;
        match &answer {
            Err(CallFailed::TimedOut) => guard.remove().await,
            // A run that could not start made no container.
            Err(CallFailed::Start(_)) | Ok(_) => guard.disarm(),
        }
        answer
    }

    /// `rm -f` of every container in flight (one call for each engine file,
    /// [`REMOVE_TIMEOUT`] each); answers how many were named.
    pub async fn remove_in_flight(&self) -> usize {
        let entries = self.inner.in_flight.entries();
        let mut files: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
        for (name, file) in &entries {
            files.entry(file.clone()).or_default().push(name.clone());
        }
        let snapshot: Vec<_> = std::env::vars_os().collect();
        for (file, names) in &files {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            // A failure is ignored: the daemon is stopping.
            let _ = call(
                file,
                &std::env::temp_dir(),
                &rm_args(&names),
                &[],
                REMOVE_TIMEOUT,
                &snapshot,
            )
            .await;
            for name in names {
                self.inner.in_flight.remove(name);
            }
        }
        entries.len()
    }

    /// Holds every container path back until the returned gate is dropped
    /// (the daemon's start sweep). Every container path waits in
    /// [`Self::after_sweep`].
    pub fn begin_sweep(&self) -> SweepGate {
        SweepGate(self.inner.in_flight.begin_sweep())
    }

    /// Answers at once when no sweep is held, else when the gate is dropped.
    /// The gate lives with the in-flight set, which every path that makes a
    /// container holds ([`InFlight::before_start`] waits on it).
    pub async fn after_sweep(&self) {
        self.inner.in_flight.after_sweep().await;
    }

    /// Removes every container labelled `smithagents.home=<home_label(home)>`
    /// (they keep nothing), and the volumes so labelled whose `id12_of` is a
    /// closed agent's and no open agent's (decision 151). A volume of the
    /// scheme whose `<id12>` is no row's is kept and counted in `kept`, never
    /// removed by the daemon; a name not of the scheme is left alone and not
    /// counted. Both listings are read before anything is removed. No check
    /// runs and no status is kept (plan 1's ruling (c)): the file is the
    /// lookup's, and the engine's status stays as it was.
    ///
    /// # Errors
    ///
    /// `Unavailable` when the lookup gives no file (none found, the guard, a
    /// flag's file not usable); `Call` when a listing cannot run, fails or
    /// times out (nothing is removed then).
    pub async fn sweep(
        &self,
        home: &Path,
        agents: &ContainerAgentIds,
    ) -> Result<Swept, SweepFailed> {
        let EngineFile::Found { path: file, .. } = self.inner.lookup.file() else {
            return Err(SweepFailed::Unavailable);
        };
        let label = home_label(home);
        let snapshot: Vec<_> = std::env::vars_os().collect();
        let ask = |args: Vec<String>| {
            let (file, snapshot) = (&file, &snapshot);
            async move { call(file, home, &args, &[], CALL_TIMEOUT, snapshot).await }
        };
        let (containers, containers_cut) = listing(ask(ps_args(&label)).await)?;
        let (volumes, volumes_cut) = listing(ask(volume_ls_args(&label)).await)?;
        let (doomed, kept) = volumes_to_remove(&volumes, agents);
        let mut swept = Swept {
            kept,
            // A listing cut at its cap left names unseen: something is left.
            left: usize::from(containers_cut) + usize::from(volumes_cut),
            ..Swept::default()
        };
        if !containers.is_empty() {
            let names: Vec<&str> = containers.iter().map(String::as_str).collect();
            swept.containers = removed(ask(rm_args(&names)).await, names.len());
            swept.left += names.len() - swept.containers;
        }
        if !doomed.is_empty() {
            let names: Vec<&str> = doomed.iter().map(String::as_str).collect();
            swept.volumes = removed(ask(volume_rm_args(&names)).await, names.len());
            swept.left += names.len() - swept.volumes;
        }
        Ok(swept)
    }

    /// Reads from the store whether the engine is wanted and keeps it for
    /// [`Self::status`]; runs nothing.
    pub async fn settle(&self) -> bool {
        self.need().await.is_some()
    }

    /// From what is kept, runs and reads nothing: `unknown` unless wanted,
    /// then the answer held, else `unknown`; with the built image's build laid
    /// over it (a running build says `building`, a failed one `failed` while
    /// the image is not `present`), so a check during a build never says
    /// `missing`.
    pub fn status(&self) -> ContainerEngineStatus {
        if !self.inner.wanted.load(Ordering::Relaxed) {
            return ContainerEngineStatus::default();
        }
        let mut status = self
            .held()
            .map(|(_, answer)| answer.status)
            .unwrap_or_default();
        if let Some(image) = status.image.as_mut().filter(|i| i.name == BUILT_IMAGE) {
            match &*self.build_state() {
                BuildState::Idle => {}
                BuildState::Building => {
                    image.state = ImageState::Building;
                    image.sentence = None;
                }
                BuildState::Failed(sentence) if image.state != ImageState::Present => {
                    image.state = ImageState::Failed;
                    image.sentence = Some(sentence.clone());
                }
                BuildState::Failed(_) => {}
            }
        }
        status
    }

    /// Whether the built image's build is running.
    pub fn building(&self) -> bool {
        matches!(*self.build_state(), BuildState::Building)
    }

    /// The right to run the build, or `None` while one runs. A build that
    /// failed may be run again.
    pub fn try_begin_build(&self) -> Option<BuildTicket> {
        let mut state = self.build_state();
        if matches!(*state, BuildState::Building) {
            return None;
        }
        *state = BuildState::Building;
        drop(state);
        Some(BuildTicket {
            engine: self.clone(),
        })
    }

    /// Builds [`BUILT_IMAGE`] from [`DOCKERFILE`] with the engine `ready`
    /// found, in `cwd`, handed no value, for at most [`BUILD_TIMEOUT`]; the
    /// build's process group is killed at that time, when `cancel` fires and
    /// when this future is dropped. After every end but a cancel the engine is
    /// checked once, so the held answer is about the stored image again.
    /// Logs `container image build started` and `container image build ended`
    /// with the end's word; nothing the engine printed.
    pub async fn build_image(
        &self,
        ticket: BuildTicket,
        ready: &ReadyEngine,
        cwd: &Path,
        cancel: CancellationToken,
    ) -> BuildEnd {
        tracing::info!("container image build started");
        let snapshot: Vec<_> = std::env::vars_os().collect();
        let input = Input {
            bytes: DOCKERFILE.as_bytes(),
            line_max: BUILD_LINE_MAX,
        };
        let args = build_args(BUILT_IMAGE);
        let run = call_with_input(
            &ready.file,
            cwd,
            &args,
            &[],
            BUILD_TIMEOUT,
            &snapshot,
            input,
        );
        let answer = tokio::select! {
            () = cancel.cancelled() => None,
            answer = run => Some(answer),
        };
        let (end, sentence) = ended(answer);
        if let Some(sentence) = sentence {
            ticket.fail(sentence);
        }
        if end != BuildEnd::Cancelled {
            self.check().await;
        }
        drop(ticket);
        tracing::info!(end = %end.word(), "container image build ended");
        end
    }

    fn build_state(&self) -> std::sync::MutexGuard<'_, BuildState> {
        self.inner
            .build
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// When wanted: runs the check (one at a time), keeps and returns its
    /// answer. When not: runs nothing and returns `unknown`.
    pub async fn check(&self) -> ContainerEngineStatus {
        let Some(image) = self.need().await else {
            return ContainerEngineStatus::default();
        };
        self.run_check(&image).await.status
    }

    /// [`Self::ready_with`] over [`USABLE_FOR`] and [`REFUSES_FOR`].
    ///
    /// # Errors
    ///
    /// The status that is not `ready`, with its sentence.
    #[allow(clippy::result_large_err)]
    pub async fn ready(&self, image: &str) -> Result<ReadyEngine, ContainerEngineStatus> {
        self.ready_with(image, USABLE_FOR, REFUSES_FOR).await
    }

    /// For the first container agent of a daemon's run, as plan 2 makes it
    /// (ruling (c): runs `docker` wanted or not, which is not a breach of
    /// the "never before" rule), for the `image` the caller's defaults name
    /// (the built image's name when they name none). A held answer is used
    /// only when it was made for that image (a refusal that names no image,
    /// an engine-level one, is for any): a ready answer whose image is
    /// present while it is younger than `usable_for`, any other answer
    /// (a refusal, or ready with the image not present) while it is younger
    /// than `refuses_for`; else it checks again.
    ///
    /// # Errors
    ///
    /// The status that is not `ready` (held or found by the check), with its
    /// sentence.
    #[allow(clippy::result_large_err)]
    pub async fn ready_with(
        &self,
        image: &str,
        usable_for: Duration,
        refuses_for: Duration,
    ) -> Result<ReadyEngine, ContainerEngineStatus> {
        if let Some((at, answer)) = self.held() {
            if answer.is_for(image) {
                let limit = if answer.is_usable() {
                    usable_for
                } else {
                    refuses_for
                };
                if at.elapsed() < limit {
                    return into_ready(answer);
                }
            }
        }
        into_ready(self.run_check(image).await)
    }

    /// The image to inspect when the engine is wanted, else `None`; keeps
    /// the answer for [`Self::status`].
    async fn need(&self) -> Option<String> {
        let store = &self.inner.store;
        let (defaults, open) =
            tokio::join!(store.agent_defaults(), store.has_open_container_agent());
        let wanted = match (defaults, open) {
            (Ok(defaults), Ok(open)) => {
                let image = defaults
                    .isolation
                    .container
                    .image
                    .unwrap_or_else(|| BUILT_IMAGE.to_owned());
                (defaults.isolation.default == Isolation::Container || open).then_some(image)
            }
            _ => {
                // The error is not logged: it can hold text from the store.
                tracing::warn!("the container engine's need could not be read from the store");
                None
            }
        };
        self.inner.wanted.store(wanted.is_some(), Ordering::Relaxed);
        wanted
    }

    /// Runs the check, one at a time; keeps and logs its answer.
    async fn run_check(&self, image: &str) -> EngineAnswer {
        let _one_at_a_time = self.inner.checking.lock().await;
        let answer = check_engine(
            &self.inner.lookup,
            image,
            self.inner.timeout,
            std::env::vars_os().collect(),
        )
        .await;
        let state = answer.status.state;
        let mut held = self
            .inner
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *held = Some((Instant::now(), answer.clone()));
        drop(held);
        let last = self
            .inner
            .last_state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(state);
        if last == Some(state) {
            tracing::debug!(state = %state.word(), "container engine checked");
        } else {
            tracing::info!(state = %state.word(), "container engine checked");
        }
        answer
    }

    fn held(&self) -> Option<(Instant, EngineAnswer)> {
        self.inner
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// How a build ended, from its call's answer (`None`: cancelled), and the
/// image's sentence when it did not build.
fn ended(answer: Option<Result<Called, CallFailed>>) -> (BuildEnd, Option<String>) {
    match answer {
        None => (BuildEnd::Cancelled, None),
        Some(Ok(called)) if called.status == Some(0) => (BuildEnd::Built, None),
        Some(Ok(called)) => {
            let sentence = called
                .last_line
                .map_or_else(|| BUILD_SAID_NOTHING.to_owned(), |line| build_failed(&line));
            (BuildEnd::Failed, Some(sentence))
        }
        Some(Err(CallFailed::TimedOut)) => {
            (BuildEnd::NotInTime, Some(BUILD_NOT_IN_TIME.to_owned()))
        }
        // The image's sentence, never the engine's own: a later check that
        // finds the engine ready would show an engine sentence beside Build.
        Some(Err(CallFailed::Start(_))) => {
            (BuildEnd::NotStarted, Some(BUILD_SAID_NOTHING.to_owned()))
        }
    }
}

/// Held by the daemon's start sweep: every container path waits in
/// [`ContainerEngine::after_sweep`] until it is dropped.
#[must_use]
pub struct SweepGate(tokio::sync::watch::Sender<bool>);

impl Drop for SweepGate {
    fn drop(&mut self) {
        self.0.send_replace(false);
    }
}

impl std::fmt::Debug for SweepGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SweepGate").finish()
    }
}

/// What a sweep did, in counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Swept {
    /// Containers removed.
    pub containers: usize,
    /// Volumes removed.
    pub volumes: usize,
    /// Volumes of the scheme that no agent row names: kept.
    pub kept: usize,
    /// Containers and volumes the sweep asked to remove and that were not
    /// removed (a removal that did not run, failed or removed fewer).
    pub left: usize,
}

/// Why a sweep did not run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SweepFailed {
    /// No engine file (none found, the guard, a flag's file not usable).
    Unavailable,
    /// A listing could not run, failed or timed out.
    Call,
}

/// The daemon's start, holding `gate` until done: the sweep of what the
/// store's container agents say, when the engine is wanted
/// ([`ContainerEngine::settle`]) or when a close left volumes to it (a sweep
/// is owed). An owed sweep runs `sweep` directly: no check, no image test and
/// no change to the engine's status. A full sweep (nothing left) clears the
/// count it read before it listed anything, so a close that owes again
/// meanwhile is kept; a close's own removal never clears it.
pub async fn sweep_at_start(
    engine: ContainerEngine,
    store: Store,
    home: PathBuf,
    gate: SweepGate,
) -> Option<Swept> {
    let _gate = gate;
    let wanted = engine.settle().await;
    let owed = store.container_sweep_owed().await.unwrap_or_else(|_| {
        // The error is not logged: it can hold text from the store.
        tracing::warn!("the container sweep's owed mark could not be read");
        0
    });
    if !wanted && owed == 0 {
        return None;
    }
    let swept = sweep_after_read(&engine, &home, store.container_agent_ids().await).await;
    let full = owed > 0 && swept.is_some_and(|s| s.left == 0);
    if full && store.clear_container_sweep_owed(owed).await.is_err() {
        tracing::warn!("the container sweep's owed mark could not be cleared");
    }
    swept
}

/// The sweep once the agents were read. An `Err` logs `the container sweep
/// could not read the agents`, runs nothing and answers `None`; else the
/// sweep, logged `container sweep finished`; one that did not run is logged
/// `the container sweep did not run` and answers `None`. Nothing logged
/// holds a name, a path or what the engine printed.
pub async fn sweep_after_read(
    engine: &ContainerEngine,
    home: &Path,
    agents: Result<ContainerAgentIds, StoreError>,
) -> Option<Swept> {
    let Ok(agents) = agents else {
        // The error is not logged: it can hold text from the store.
        tracing::warn!("the container sweep could not read the agents");
        return None;
    };
    match engine.sweep(home, &agents).await {
        Ok(swept) => {
            tracing::info!(
                containers = swept.containers,
                volumes = swept.volumes,
                kept = swept.kept,
                "container sweep finished"
            );
            Some(swept)
        }
        Err(_) => {
            tracing::warn!("the container sweep did not run");
            None
        }
    }
}

/// The names a listing printed, one a line. A listing that did not run, or
/// did not exit 0, is `Call`. A name that starts with `-` is skipped (the
/// removal would read it as an option), and so is a last line of output cut
/// at its cap (it may be half a name); the flag says the listing was cut, so
/// names were never seen.
fn listing(answer: Result<Called, CallFailed>) -> Result<(Vec<String>, bool), SweepFailed> {
    let called = answer.map_err(|_| SweepFailed::Call)?;
    if called.status != Some(0) {
        return Err(SweepFailed::Call);
    }
    let mut lines: Vec<&str> = called.stdout.lines().collect();
    let cut = u64::try_from(called.stdout.len()).is_ok_and(|kept| kept >= OUTPUT_MAX);
    if cut {
        lines.pop();
    }
    let names = lines
        .into_iter()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('-'))
        .map(str::to_owned)
        .collect();
    Ok((names, cut))
}

/// How many of `asked` a removal reports it removed (it prints each name);
/// none when it did not run.
fn removed(answer: Result<Called, CallFailed>, asked: usize) -> usize {
    answer.map_or(0, |called| {
        called
            .stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count()
            .min(asked)
    })
}

/// The listed volumes of the scheme whose `<id12>` is a closed agent's and
/// no open agent's, and how many of the scheme no agent row names (those are
/// kept). A name not of the scheme is no part of either.
fn volumes_to_remove(volumes: &[String], agents: &ContainerAgentIds) -> (Vec<String>, usize) {
    let id12s = |ids: &[AgentId]| -> BTreeSet<String> {
        ids.iter()
            .filter_map(|id| id12_of(&ContainerNames::of(*id).turn).map(str::to_owned))
            .collect()
    };
    let (open, closed) = (id12s(&agents.open), id12s(&agents.closed));
    let mut doomed = Vec::new();
    let mut kept = 0;
    for volume in volumes {
        let Some(id12) = id12_of(volume) else {
            continue;
        };
        if open.contains(id12) {
            continue;
        }
        if closed.contains(id12) {
            doomed.push(volume.clone());
        } else {
            kept += 1;
        }
    }
    (doomed, kept)
}

/// A ready answer as the engine it is, else the status as the refusal. A
/// ready answer always has a file, a version and an image; one that has not
/// is answered as the refusal it holds.
#[allow(clippy::result_large_err)]
fn into_ready(answer: EngineAnswer) -> Result<ReadyEngine, ContainerEngineStatus> {
    let status = answer.status;
    if status.state != EngineState::Ready {
        return Err(status);
    }
    match (answer.file, status.version.clone(), status.image.clone()) {
        (Some(file), Some(version), Some(image)) => Ok(ReadyEngine {
            file,
            version,
            image,
        }),
        _ => Err(status),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn called(status: Option<i32>, last_line: Option<&str>) -> Called {
        Called {
            status,
            stdout: String::new(),
            last_line: last_line.map(str::to_owned),
        }
    }

    #[test]
    fn a_build_s_end_and_its_sentence_follow_from_its_answer() {
        assert_eq!(ended(None), (BuildEnd::Cancelled, None));
        assert_eq!(
            ended(Some(Ok(called(Some(0), None)))),
            (BuildEnd::Built, None)
        );
        assert_eq!(
            ended(Some(Ok(called(Some(1), Some("no space left"))))),
            (BuildEnd::Failed, Some(build_failed("no space left")))
        );
        // A signal ends the process with no code: a failure too.
        assert_eq!(
            ended(Some(Ok(called(None, Some("killed"))))),
            (BuildEnd::Failed, Some(build_failed("killed")))
        );
        // Nothing on standard error: the sentence that says so.
        assert_eq!(
            ended(Some(Ok(called(Some(1), None)))),
            (BuildEnd::Failed, Some(BUILD_SAID_NOTHING.to_owned()))
        );
        assert_eq!(
            ended(Some(Err(CallFailed::TimedOut))),
            (BuildEnd::NotInTime, Some(BUILD_NOT_IN_TIME.to_owned()))
        );
        // The file could not be started: the image's sentence, not the engine's.
        assert_eq!(
            ended(Some(Err(CallFailed::Start(std::io::ErrorKind::NotFound)))),
            (BuildEnd::NotStarted, Some(BUILD_SAID_NOTHING.to_owned()))
        );
    }
}
