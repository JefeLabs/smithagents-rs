//! Where the start page's operations over SSH run: a check of a machine, an
//! install, an upgrade, a reinstall, a restart and a read of the daemon's
//! log, each a future that needs a Tokio runtime ([`RemoteRunner`]).
//!
//! GPUI owns the main thread, so the runner keeps a Tokio runtime on a thread
//! of its own, as the link does; the root owns the one runner and drops it as
//! it shuts down. What the runner gives back is awaited on GPUI's foreground.
//!
//! [`CancelCopy`] is the `Remote` a run that copies is given: the page's
//! Cancel ends its copy, and nothing else of the run.

use std::future::Future;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use futures::future::BoxFuture;
use smithagents_client::remote::{
    Bundle, CheckReport, DaemonLog, Forward, MachineCheck, Remote, RemoteConfig, RemoteError, Route,
};
use smithagents_core::daemon::{DaemonInfo, DaemonVersion};
use tokio::runtime::Handle;
use tokio::sync::{oneshot, Notify};

/// A Tokio runtime on a thread of its own for the page's operations over
/// SSH. Dropping it cancels what still runs (an `ssh` it started is killed
/// with its process group), then stops and joins its thread.
///
/// It logs nothing of what a work is about.
pub struct RemoteRunner {
    handle: Handle,
    /// Dropped to stop the thread.
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl RemoteRunner {
    /// Starts the background Tokio runtime thread for remote SSH operations.
    ///
    /// # Errors
    /// Returns an error if the Tokio runtime or runner thread cannot be created.
    pub fn start() -> io::Result<RemoteRunner> {
        let tokio_runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let handle = tokio_runtime.handle().clone();
        let (stop, stopped) = oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("smithagents-remote".into())
            .spawn(move || {
                // Its works run while this waits: a stop sent or dropped
                // ends it.
                let _ = tokio_runtime.block_on(stopped);
                // Dropping the Tokio runtime drops every work still under
                // way, on this thread, before it ends: what a work holds
                // (an `ssh` under way) goes with it. It does not wait for a
                // blocking task (a host name being looked up), so whoever
                // joins this thread never waits on the network.
                tokio_runtime.shutdown_background();
            })?;
        Ok(RemoteRunner {
            handle,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    /// Signals the runner thread to stop and joins it off the calling thread.
    pub fn shutdown_async(mut self) -> impl Future<Output = ()> + Send + 'static {
        drop(self.stop.take());
        let thread = self.thread.take();
        async move {
            let Some(thread) = thread else {
                return;
            };
            let (tx, rx) = futures::channel::oneshot::channel::<()>();
            if std::thread::Builder::new()
                .name("smithagents-remote-reap".into())
                .spawn(move || {
                    let _ = thread.join();
                    let _ = tx.send(());
                })
                .is_err()
            {
                return;
            }
            let _ = rx.await;
        }
    }

    /// Runs `work` there; the answer, or None when the runner went first or
    /// the work panicked (so a run's end is always seen). The future is
    /// awaited on GPUI's foreground (it needs no Tokio runtime to be polled).
    ///
    /// Dropping the returned future does not cancel the work: it runs on to
    /// its end or to the runner's drop. A work must never block the runner's
    /// thread while it waits for the foreground (a bounded or rendezvous
    /// channel to the page, say): the root joins that thread when the app
    /// quits.
    pub fn run<T: Send + 'static>(
        &self,
        work: BoxFuture<'static, T>,
    ) -> impl Future<Output = Option<T>> + 'static {
        let task = self.handle.spawn(work);
        async move { task.await.ok() }
    }
}

/// Where a [`CancelCopy`]'s copy stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CopyPhase {
    /// No copy began yet.
    Before,
    /// The copy runs: only now does a cancel end anything.
    Running,
    /// A cancel ended the copy while it ran.
    Cancelled,
    /// The copy ended by itself, or its future was dropped.
    Ended,
}

/// What a [`CancelCopy`] and its [`CopyCanceller`] share.
struct CopySignal {
    phase: Mutex<CopyPhase>,
    /// Wakes the copy that a cancel ends.
    wake: Notify,
}

impl CopySignal {
    fn phase(&self) -> MutexGuard<'_, CopyPhase> {
        // A phase is one value, whole whatever panicked while holding it.
        self.phase.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A Remote whose copy ends at once, as a failed copy, when `cancel` is called while it runs;
/// every other call is the inner remote's, untouched. So Cancel can end the copy and nothing else.
///
/// The copy it ends is dropped where it stands (an `ssh` it started is
/// killed with its process group), and answers
/// [`RemoteError::CopyFailed`] with an empty line: whoever shows the run
/// says that it was cancelled ([`CopyCanceller::cancelled`]), not that
/// line. It is made for one run: only its first copy can be cancelled.
pub struct CancelCopy {
    inner: Arc<dyn Remote>,
    signal: Arc<CopySignal>,
}

impl CancelCopy {
    pub fn new(inner: Arc<dyn Remote>) -> (Arc<CancelCopy>, CopyCanceller) {
        let signal = Arc::new(CopySignal {
            phase: Mutex::new(CopyPhase::Before),
            wake: Notify::new(),
        });
        let remote = Arc::new(CancelCopy {
            inner,
            signal: signal.clone(),
        });
        (remote, CopyCanceller { signal })
    }
}

/// Ends the copy of the [`CancelCopy`] it was made with.
#[derive(Clone)]
pub struct CopyCanceller {
    signal: Arc<CopySignal>,
}

impl CopyCanceller {
    /// Ends the copy, when one runs. Before the copy began, after it ended
    /// and after a cancel already ended it, this does nothing.
    pub fn cancel(&self) {
        let mut phase = self.signal.phase();
        if *phase == CopyPhase::Running {
            *phase = CopyPhase::Cancelled;
            // One copy waits at most; a wake before it waits is kept.
            self.signal.wake.notify_one();
        }
    }

    /// True only when `cancel` ended a copy that was running (W1): a cancel before the copy began
    /// or after it ended changes nothing and is not said.
    ///
    /// Once true, the copy answers a failure, even when the inner remote's
    /// copy answered in the same instant: the two never disagree.
    pub fn cancelled(&self) -> bool {
        *self.signal.phase() == CopyPhase::Cancelled
    }
}

/// Marks the copy as ended when its future goes without an answer (the
/// runner was dropped), so a cancel after that ends nothing.
struct CopyUnderWay<'a>(&'a CopySignal);

impl Drop for CopyUnderWay<'_> {
    fn drop(&mut self) {
        let mut phase = self.0.phase();
        if *phase == CopyPhase::Running {
            *phase = CopyPhase::Ended;
        }
    }
}

impl Remote for CancelCopy {
    fn config(&self) -> &RemoteConfig {
        self.inner.config()
    }

    fn check(&self) -> BoxFuture<'_, Result<CheckReport, RemoteError>> {
        self.inner.check()
    }

    fn start(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        self.inner.start()
    }

    fn route(&self) -> BoxFuture<'_, Result<Route, RemoteError>> {
        self.inner.route()
    }

    fn forward(&self, remote_port: u16) -> BoxFuture<'_, Result<Forward, RemoteError>> {
        self.inner.forward(remote_port)
    }

    fn copy<'a>(
        &'a self,
        bundle: &'a Bundle,
        expected: &'a DaemonVersion,
        progress: &'a (dyn Fn(u64) + Send + Sync),
    ) -> BoxFuture<'a, Result<(), RemoteError>> {
        {
            let mut phase = self.signal.phase();
            if *phase != CopyPhase::Before {
                // Not this run's first copy: the inner remote's, as it is.
                return self.inner.copy(bundle, expected, progress);
            }
            *phase = CopyPhase::Running;
        }
        Box::pin(async move {
            let under_way = CopyUnderWay(&self.signal);
            let cancelled = self.signal.wake.notified();
            let copy = self.inner.copy(bundle, expected, progress);
            let answer = tokio::select! {
                biased;
                () = cancelled => None,
                answer = copy => Some(answer),
            };
            drop(under_way);
            // Read once more: a cancel that came as the copy answered ended
            // it too, and the caller is told so.
            match answer {
                Some(answer) if !matches!(*self.signal.phase(), CopyPhase::Cancelled) => answer,
                _ => Err(RemoteError::CopyFailed {
                    last_line: String::new(),
                }),
            }
        })
    }

    fn activate(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        self.inner.activate()
    }

    fn stop(&self) -> BoxFuture<'_, Result<(), RemoteError>> {
        self.inner.stop()
    }

    fn log(&self) -> BoxFuture<'_, Result<DaemonLog, RemoteError>> {
        self.inner.log()
    }

    fn check_machine<'a>(
        &'a self,
        connected: &'a (dyn Fn() + Send + Sync),
    ) -> BoxFuture<'a, Result<MachineCheck, RemoteError>> {
        self.inner.check_machine(connected)
    }

    fn ask_running<'a>(
        &'a self,
        info: &'a DaemonInfo,
    ) -> BoxFuture<'a, Result<DaemonVersion, RemoteError>> {
        self.inner.ask_running(info)
    }
}

impl Drop for RemoteRunner {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
