//! The container engine of this daemon: the answer of its last check, kept,
//! and whether anything wants it. `docker` is run from `check` (only when
//! wanted) and from `ready` (plan 2's first container agent), never from a
//! read of the status and never at the daemon's start.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use smithagents_core::agent::Isolation;
use smithagents_core::program::{ContainerEngineStatus, EngineState, ImageStatus};

use super::call::{call, CallFailed, Called, REMOVE_TIMEOUT};
use super::check::{check_engine, EngineAnswer, BUILT_IMAGE, CHECK_TIMEOUT};
use super::container::{rm_args, InFlight};
use super::guard::ContainerGuard;
use super::lookup::EngineLookup;
use crate::programs::{REFUSES_FOR, USABLE_FOR};
use crate::store::Store;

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

    /// Reads from the store whether the engine is wanted and keeps it for
    /// [`Self::status`]; runs nothing.
    pub async fn settle(&self) -> bool {
        self.need().await.is_some()
    }

    /// From what is kept, runs and reads nothing: `unknown` unless wanted,
    /// then the answer held, else `unknown`.
    pub fn status(&self) -> ContainerEngineStatus {
        if !self.inner.wanted.load(Ordering::Relaxed) {
            return ContainerEngineStatus::default();
        }
        self.held()
            .map(|(_, answer)| answer.status)
            .unwrap_or_default()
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
