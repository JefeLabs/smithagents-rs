//! Where the start page's operations over SSH run: a check of a machine, an
//! install, an upgrade, a reinstall, a restart and a read of the daemon's
//! log, each a future that needs a Tokio runtime ([`RemoteRunner`]).
//!
//! GPUI owns the main thread, so the runner keeps a Tokio runtime on a thread
//! of its own, as the link does; the root owns the one runner and drops it as
//! it shuts down. What the runner gives back is awaited on GPUI's foreground.

use std::future::Future;
use std::thread::JoinHandle;

use futures::future::BoxFuture;
use tokio::runtime::Handle;
use tokio::sync::oneshot;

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
    /// Panics, as the link's thread does, when the system cannot start a
    /// thread or a Tokio runtime.
    pub fn start() -> RemoteRunner {
        let tokio_runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime builds");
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
            })
            .expect("remote runner thread spawns");
        RemoteRunner {
            handle,
            stop: Some(stop),
            thread: Some(thread),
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

impl Drop for RemoteRunner {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
