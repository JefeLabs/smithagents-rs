//! Unified background task tracking and cooperative cancellation.
//!
//! [`TaskScope`] wraps a [`TaskTracker`] and a [`CancellationToken`] so all
//! detached mutations and background jobs (agent turns, polish passes, cleanup
//! tasks) are counted for idle exit and drained cleanly on daemon shutdown.

use std::future::Future;
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// Failure returned by [`TaskScope::run_detached`].
#[derive(Debug)]
pub enum DetachedError<E> {
    /// The detached future completed with its own error.
    Service(E),
    /// The detached task panicked; its payload is withheld.
    Panicked,
    /// The detached task was cancelled before completing.
    Cancelled,
}

/// Tracks finite background tasks and coordinates cooperative shutdown.
#[derive(Clone, Default)]
pub struct TaskScope {
    tracker: TaskTracker,
    cancel: CancellationToken,
}

impl TaskScope {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn child_token(&self) -> CancellationToken {
        self.cancel.child_token()
    }

    pub fn token(&self) -> &CancellationToken {
        &self.cancel
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub async fn cancelled(&self) {
        self.cancel.cancelled().await;
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// Number of tracked tasks currently in flight.
    pub fn active_count(&self) -> usize {
        self.tracker.len()
    }

    /// Spawns a tracked async task on the current Tokio runtime.
    pub fn spawn<F>(&self, fut: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.tracker.spawn(fut)
    }

    /// Spawns a tracked blocking task on Tokio's blocking pool.
    pub fn spawn_blocking<F, R>(&self, f: F) -> JoinHandle<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        self.tracker.spawn_blocking(f)
    }

    /// Spawns `fut` once on the tracker and awaits it, withholding any panic
    /// payload and converting `JoinError` into [`DetachedError`].
    pub async fn run_detached<T, E, F>(&self, fut: F) -> Result<T, DetachedError<E>>
    where
        T: Send + 'static,
        E: Send + 'static,
        F: Future<Output = Result<T, E>> + Send + 'static,
    {
        match self.tracker.spawn(fut).await {
            Ok(Ok(val)) => Ok(val),
            Ok(Err(err)) => Err(DetachedError::Service(err)),
            Err(join_err) => {
                // Never log panic payload text; only whether it panicked.
                tracing::error!(panicked = join_err.is_panic(), "service task failed");
                if join_err.is_panic() {
                    Err(DetachedError::Panicked)
                } else {
                    Err(DetachedError::Cancelled)
                }
            }
        }
    }

    /// Signals cancellation, closes the tracker, and waits up to `grace` for
    /// all tracked tasks to finish. Returns `true` if all tasks completed
    /// within `grace`.
    pub async fn shutdown(&self, grace: Duration) -> bool {
        self.cancel.cancel();
        self.tracker.close();
        tokio::time::timeout(grace, self.tracker.wait())
            .await
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[tokio::test]
    async fn task_scope_tracks_active_count_cancels_on_shutdown_and_withholds_panics() {
        let scope = TaskScope::new();
        assert_eq!(scope.active_count(), 0);

        let panic_res: Result<(), DetachedError<&'static str>> = scope
            .run_detached(async {
                panic!("secret panic payload 123");
            })
            .await;
        assert!(matches!(panic_res, Err(DetachedError::Panicked)));

        let exited = Arc::new(AtomicBool::new(false));
        let exited_clone = Arc::clone(&exited);
        let cancel = scope.child_token();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        scope.spawn(async move {
            let _ = started_tx.send(());
            cancel.cancelled().await;
            exited_clone.store(true, Ordering::SeqCst);
        });
        started_rx.await.unwrap();
        assert_eq!(scope.active_count(), 1);

        assert!(scope.shutdown(Duration::from_secs(2)).await);
        assert!(exited.load(Ordering::SeqCst));
        assert_eq!(scope.active_count(), 0);
    }
}
