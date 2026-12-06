//! Background coalescing persistence worker for atomic file writes.
//!
//! Runs a single dedicated OS thread (`"smithagents-persist"`) so `write_all` +
//! `sync_all` + atomic rename never blocks the GPUI main thread.
//!
//! With the `test-support` feature (this crate's tests only), a worker can be
//! made without that thread ([`PersistenceWorker::held`]): the same queue
//! holds what is queued until the test runs it on its own thread.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use futures::future::Either;

use crate::atomic_file;

type FileKey = (PathBuf, String);
type ErrorCallback = Box<dyn FnOnce(io::Error) + Send>;

/// A change to a file made from what the file holds when the change's turn
/// comes, on the worker's thread: it reads the file and answers the bytes to
/// write over it. A store that writes over a file key by key (keeping what
/// another write left there) queues one of these instead of bytes made
/// earlier.
pub type FileUpdate = Box<dyn FnOnce() -> io::Result<Vec<u8>> + Send>;

/// An update, and who is told when it fails.
struct QueuedUpdate {
    make: FileUpdate,
    on_error: Option<ErrorCallback>,
}

struct PendingWrite {
    /// The whole bytes to write first; `None` when only updates are queued.
    bytes: Option<Vec<u8>>,
    /// The updates queued after `bytes`, each made and written in its turn,
    /// each with its own failure callback.
    updates: Vec<QueuedUpdate>,
    /// Told when `bytes` fail: the callbacks of every write of whole bytes
    /// coalesced into them.
    on_errors: Vec<ErrorCallback>,
    /// Answered with `bytes`' outcome.
    waiters: Vec<oneshot::Sender<io::Result<()>>>,
}

#[derive(Default)]
struct PendingQueue {
    order: VecDeque<FileKey>,
    entries: HashMap<FileKey, PendingWrite>,
    flushes: Vec<oneshot::Sender<()>>,
    shutdown: bool,
}

/// Coalescing background writer owned by [`AppRoot`](crate::app_root::AppRoot).
///
/// - Writes to **different** files execute in FIFO arrival order.
/// - Multiple writes to the **same** `(dir, file_name)` while queued coalesce
///   to the latest bytes while preserving all confirmation waiters.
/// - Updates ([`FileUpdate`]) to the same file never coalesce: each is made
///   from what the file holds after the writes queued before it, in order;
///   whole bytes queued after them replace them.
/// - A failure is told to its own callbacks only: an update's to that
///   update's, whole bytes' to theirs. When whole bytes replace pending
///   updates, the updates' failure callbacks are dropped with them, and the
///   bytes' own callbacks report a failure of the write.
pub struct PersistenceWorker {
    queue: Arc<(Mutex<PendingQueue>, Condvar)>,
    thread: Mutex<Option<JoinHandle<()>>>,
    timed_out: AtomicBool,
}

impl std::fmt::Debug for PersistenceWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersistenceWorker").finish_non_exhaustive()
    }
}

impl PersistenceWorker {
    /// Starts the dedicated persistence thread (`"smithagents-persist"`).
    ///
    /// # Errors
    ///
    /// The thread cannot be spawned.
    pub fn start() -> io::Result<Self> {
        let queue = Arc::new((Mutex::new(PendingQueue::default()), Condvar::new()));
        let worker_queue = queue.clone();
        let thread = std::thread::Builder::new()
            .name("smithagents-persist".into())
            .spawn(move || worker_loop(&worker_queue))?;
        Ok(Self {
            queue,
            thread: Mutex::new(Some(thread)),
            timed_out: AtomicBool::new(false),
        })
    }

    /// A worker with no thread of its own, for tests: what is queued stays
    /// in the same queue, coalescing as it would while the thread is busy,
    /// until [`PersistenceWorker::drain`] runs it on the calling thread
    /// through the same writes. [`PersistenceWorker::flush_async`] and
    /// dropping it drain it too, so no other thread ever wakes the caller.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn held() -> Self {
        Self {
            queue: Arc::new((Mutex::new(PendingQueue::default()), Condvar::new())),
            thread: Mutex::new(None),
            timed_out: AtomicBool::new(false),
        }
    }

    /// Runs every write and flush queued now, in the order the worker's
    /// thread would, on the calling thread; a write's waiters and failure
    /// callbacks are answered here.
    #[cfg(any(test, feature = "test-support"))]
    pub fn drain(&self) {
        drain_queue(&self.queue);
    }

    /// What is queued now, file by file, in the order it would be written.
    #[cfg(any(test, feature = "test-support"))]
    pub fn queued(&self) -> Vec<QueuedFile> {
        let (lock, _) = &*self.queue;
        let guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .order
            .iter()
            .filter_map(|key| {
                guard.entries.get(key).map(|entry| QueuedFile {
                    file_name: key.1.clone(),
                    bytes: entry.bytes.is_some(),
                    updates: entry.updates.len(),
                })
            })
            .collect()
    }

    /// Enqueues a non-blocking, fire-and-forget coalesced write.
    pub fn enqueue(
        &self,
        dir: PathBuf,
        file_name: String,
        bytes: Vec<u8>,
        on_error: Option<ErrorCallback>,
    ) {
        self.push_job(dir, file_name, bytes, on_error, None);
    }

    /// Enqueues a non-blocking, fire-and-forget change to a file, made from
    /// what the file holds when its turn comes ([`FileUpdate`]).
    pub fn enqueue_update(
        &self,
        dir: PathBuf,
        file_name: String,
        update: FileUpdate,
        on_error: Option<ErrorCallback>,
    ) {
        let (lock, cv) = &*self.queue;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.shutdown {
            if let Some(cb) = on_error {
                cb(io::Error::other("persistence worker shut down"));
            }
            return;
        }
        let key = (dir, file_name);
        let update = QueuedUpdate {
            make: update,
            on_error,
        };
        if let Some(existing) = guard.entries.get_mut(&key) {
            existing.updates.push(update);
        } else {
            guard.order.push_back(key.clone());
            guard.entries.insert(
                key,
                PendingWrite {
                    bytes: None,
                    updates: vec![update],
                    on_errors: Vec::new(),
                    waiters: Vec::new(),
                },
            );
        }
        cv.notify_one();
    }

    /// Enqueues a coalesced write and resolves once it has durably landed on
    /// disk (or failed).
    ///
    /// # Errors
    ///
    /// The future answers the write's error, or one of its own when the
    /// worker stopped before the write.
    pub fn write_confirmed(
        &self,
        dir: PathBuf,
        file_name: String,
        bytes: Vec<u8>,
    ) -> impl Future<Output = io::Result<()>> + Send + 'static {
        let (tx, rx) = oneshot::channel();
        self.push_job(dir, file_name, bytes, None, Some(tx));
        async move {
            rx.await
                .unwrap_or_else(|_| Err(io::Error::other("persistence worker stopped")))
        }
    }

    /// Drains all currently queued writes off the calling thread, bounded by
    /// `timeout`. Returns `true` if the queue flushed within `timeout`, `false`
    /// if `timeout` elapsed first.
    pub fn flush_async(
        self: &Arc<Self>,
        timeout: Duration,
    ) -> impl Future<Output = bool> + Send + 'static {
        // A worker with no thread of its own ([`PersistenceWorker::held`]) is
        // drained here, on the calling thread, and starts no thread to wait.
        let held = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none();
        if held {
            drain_queue(&self.queue);
            return Either::Left(std::future::ready(true));
        }
        let (tx, rx) = oneshot::channel::<()>();
        {
            let (lock, cv) = &*self.queue;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            if guard.shutdown {
                drop(guard);
                let _ = tx.send(());
            } else {
                guard.flushes.push(tx);
                cv.notify_one();
            }
        }
        let worker = self.clone();
        Either::Right(async move {
            let (done_tx, done_rx) = oneshot::channel::<bool>();
            let waiter = std::thread::Builder::new()
                .name("smithagents-persist-flush".into())
                .spawn(move || {
                    let deadline = Instant::now() + timeout;
                    let mut rx = rx;
                    loop {
                        match rx.try_recv() {
                            Ok(Some(())) => {
                                let _ = done_tx.send(true);
                                return;
                            }
                            Ok(None) => {}
                            Err(_) => {
                                // Sender dropped => worker exited.
                                let _ = done_tx.send(true);
                                return;
                            }
                        }
                        let now = Instant::now();
                        if now >= deadline {
                            worker.timed_out.store(true, Ordering::SeqCst);
                            let _ = done_tx.send(false);
                            return;
                        }
                        let step = (deadline - now).min(Duration::from_millis(5));
                        std::thread::sleep(step);
                    }
                });
            if waiter.is_err() {
                return false;
            }
            done_rx.await.unwrap_or(false)
        })
    }

    fn push_job(
        &self,
        dir: PathBuf,
        file_name: String,
        bytes: Vec<u8>,
        on_error: Option<ErrorCallback>,
        waiter: Option<oneshot::Sender<io::Result<()>>>,
    ) {
        let (lock, cv) = &*self.queue;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.shutdown {
            if let Some(tx) = waiter {
                let _ = tx.send(Err(io::Error::other("persistence worker shut down")));
            }
            if let Some(cb) = on_error {
                cb(io::Error::other("persistence worker shut down"));
            }
            return;
        }
        let key = (dir, file_name);
        if let Some(existing) = guard.entries.get_mut(&key) {
            // Whole bytes stand over what was queued before them.
            existing.bytes = Some(bytes);
            existing.updates.clear();
            if let Some(cb) = on_error {
                existing.on_errors.push(cb);
            }
            if let Some(tx) = waiter {
                existing.waiters.push(tx);
            }
        } else {
            guard.order.push_back(key.clone());
            guard.entries.insert(
                key,
                PendingWrite {
                    bytes: Some(bytes),
                    updates: Vec::new(),
                    on_errors: on_error.into_iter().collect(),
                    waiters: waiter.into_iter().collect(),
                },
            );
        }
        cv.notify_one();
    }
}

impl Drop for PersistenceWorker {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.queue;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.shutdown = true;
            cv.notify_all();
        }
        let thread = self
            .thread
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        match thread {
            // The thread writes what is queued before it ends.
            Some(handle) => {
                if !self.timed_out.load(Ordering::SeqCst) {
                    let _ = handle.join();
                }
            }
            // A worker with no thread of its own writes it here, as the
            // thread would.
            None => drain_queue(&self.queue),
        }
    }
}

/// What the queue holds for one file ([`PersistenceWorker::queued`]).
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedFile {
    pub file_name: String,
    /// Whether whole bytes are queued for it.
    pub bytes: bool,
    /// How many updates ([`FileUpdate`]) are queued after them.
    pub updates: usize,
}

enum NextWork {
    Write { key: FileKey, job: PendingWrite },
    Flush(Vec<oneshot::Sender<()>>),
}

/// The next thing to do, in the queue's order: the oldest file's write, then
/// the flushes once no write is left; `None` when nothing is queued.
fn next_work(queue: &mut PendingQueue) -> Option<NextWork> {
    while let Some(key) = queue.order.pop_front() {
        if let Some(job) = queue.entries.remove(&key) {
            return Some(NextWork::Write { key, job });
        }
    }
    if queue.flushes.is_empty() {
        return None;
    }
    Some(NextWork::Flush(std::mem::take(&mut queue.flushes)))
}

fn worker_loop(queue: &(Mutex<PendingQueue>, Condvar)) {
    let (lock, cv) = queue;
    loop {
        let next = {
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(next) = next_work(&mut guard) {
                    break next;
                }
                if guard.shutdown {
                    return;
                }
                guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
        };
        run_work(next);
    }
}

/// Does what is queued now on the calling thread, as [`worker_loop`] does,
/// and returns once nothing is left.
fn drain_queue(queue: &(Mutex<PendingQueue>, Condvar)) {
    let (lock, _) = queue;
    loop {
        let next = next_work(&mut lock.lock().unwrap_or_else(PoisonError::into_inner));
        match next {
            Some(next) => run_work(next),
            None => return,
        }
    }
}

fn run_work(next: NextWork) {
    match next {
        NextWork::Write {
            key: (dir, file_name),
            job,
        } => write_job(&dir, &file_name, job),
        NextWork::Flush(flushes) => {
            for tx in flushes {
                let _ = tx.send(());
            }
        }
    }
}

/// Writes the job's bytes, then makes and writes each update in turn, so
/// each reads what the one before it left. One that fails does not stop the
/// others, and each failure is told to its own callbacks only: the bytes'
/// to the waiters and the callbacks of the bytes, an update's to its own.
fn write_job(dir: &Path, file_name: &str, job: PendingWrite) {
    let PendingWrite {
        bytes,
        updates,
        on_errors,
        waiters,
    } = job;
    let written = match bytes {
        Some(bytes) => atomic_file::write_private(dir, file_name, &bytes),
        None => Ok(()),
    };
    match written {
        Ok(()) => {
            for tx in waiters {
                let _ = tx.send(Ok(()));
            }
        }
        Err(err) => {
            let kind = err.kind();
            let msg = err.to_string();
            for tx in waiters {
                let _ = tx.send(Err(io::Error::new(kind, msg.clone())));
            }
            for cb in on_errors {
                cb(io::Error::new(kind, msg.clone()));
            }
        }
    }
    for update in updates {
        let made = (update.make)();
        let written = made.and_then(|bytes| atomic_file::write_private(dir, file_name, &bytes));
        if let (Err(err), Some(cb)) = (written, update.on_error) {
            cb(err);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

    use futures::executor::block_on;

    use super::*;

    #[test]
    fn coalesces_latest_write_per_file_and_preserves_fifo_across_files() {
        let dir = tempfile::tempdir().unwrap();
        let path_a = dir.path().to_path_buf();
        let path_b = dir.path().to_path_buf();

        // Hold the worker's queue lock so we can inspect queue coalescing deterministically.
        let worker = Arc::new(PersistenceWorker::start().unwrap());
        {
            let (lock, _) = &*worker.queue;
            let _guard = lock.lock().unwrap();
            // Worker is idle waiting on condvar; dropping _guard is tested below,
            // wait: push_job locks worker.queue, so let's test coalescing on a
            // detached queue + end-to-end persistence on worker.
        }

        // Direct queue coalescing invariant: 1 queue slot per key, latest bytes,
        // preserving FIFO across distinct files and accumulating all confirmation waiters.
        let worker2 = PersistenceWorker {
            queue: Arc::new((Mutex::new(PendingQueue::default()), Condvar::new())),
            thread: Mutex::new(None),
            timed_out: AtomicBool::new(false),
        };
        let mut w1 = Vec::new();
        for payload in [b"a1".to_vec(), b"a2".to_vec(), b"a3".to_vec()] {
            let (tx, rx) = oneshot::channel();
            w1.push(rx);
            worker2.push_job(path_a.clone(), "a.json".to_owned(), payload, None, Some(tx));
        }
        worker2.push_job(
            path_b.clone(),
            "b.json".to_owned(),
            b"b1".to_vec(),
            None,
            None,
        );
        worker2.push_job(
            path_a.clone(),
            "a.json".to_owned(),
            b"a4".to_vec(),
            None,
            None,
        );
        {
            let (lock, _) = &*worker2.queue;
            let q = lock.lock().unwrap();
            assert_eq!(q.order.len(), 2, "coalesced keys occupy one FIFO slot each");
            assert_eq!(q.order[0].1, "a.json");
            assert_eq!(q.order[1].1, "b.json");
            let entry_a = &q.entries[&(path_a.clone(), "a.json".to_owned())];
            assert_eq!(entry_a.bytes.as_deref(), Some(&b"a4"[..]));
            assert_eq!(entry_a.waiters.len(), 3, "every waiter is preserved");
        }
        // Drain worker2 queue manually through the same worker_loop Exit path:
        {
            let (lock, _) = &*worker2.queue;
            let mut q = lock.lock().unwrap();
            q.shutdown = true;
        }
        worker_loop(&worker2.queue);
        for rx in w1 {
            assert!(block_on(rx).unwrap().is_ok());
        }
        assert_eq!(fs::read(dir.path().join("a.json")).unwrap(), b"a4");
        assert_eq!(fs::read(dir.path().join("b.json")).unwrap(), b"b1");

        // End-to-end FIFO + flush_async on the live background thread:
        worker.enqueue(
            dir.path().to_path_buf(),
            "first.txt".to_owned(),
            b"one".to_vec(),
            None,
        );
        worker.enqueue(
            dir.path().to_path_buf(),
            "second.txt".to_owned(),
            b"two".to_vec(),
            None,
        );
        worker.enqueue(
            dir.path().to_path_buf(),
            "first.txt".to_owned(),
            b"one-updated".to_vec(),
            None,
        );
        assert!(block_on(worker.flush_async(Duration::from_secs(2))));
        assert_eq!(
            fs::read(dir.path().join("first.txt")).unwrap(),
            b"one-updated"
        );
        assert_eq!(fs::read(dir.path().join("second.txt")).unwrap(), b"two");
    }

    #[test]
    fn updates_are_made_in_turn_from_what_the_file_holds() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("state.json");
        // Held, so that the four are queued before any is written.
        let worker = PersistenceWorker {
            queue: Arc::new((Mutex::new(PendingQueue::default()), Condvar::new())),
            thread: Mutex::new(None),
            timed_out: AtomicBool::new(false),
        };
        let append = |text: &'static str| -> FileUpdate {
            let file = file.clone();
            Box::new(move || {
                let mut held = fs::read(&file).unwrap_or_default();
                held.extend_from_slice(text.as_bytes());
                Ok(held)
            })
        };
        let key = || (dir.path().to_path_buf(), "state.json".to_owned());
        worker.enqueue(key().0, key().1, b"a".to_vec(), None);
        worker.enqueue_update(key().0, key().1, append("b"), None);
        worker.enqueue_update(key().0, key().1, append("c"), None);
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        worker.enqueue_update(
            key().0,
            key().1,
            Box::new(|| Err(io::Error::other("cannot read"))),
            Some(Box::new(move |_| flag.store(true, AtomicOrdering::SeqCst))),
        );
        {
            let (lock, _) = &*worker.queue;
            let mut q = lock.lock().unwrap();
            assert_eq!(q.order.len(), 1, "one slot for the file");
            assert_eq!(q.entries[&key()].updates.len(), 3, "updates never coalesce");
            q.shutdown = true;
        }
        worker_loop(&worker.queue);
        assert_eq!(fs::read(&file).unwrap(), b"abc");
        assert!(
            failed.load(AtomicOrdering::SeqCst),
            "a failed update is said"
        );

        // Whole bytes queued after updates stand over them.
        let worker = PersistenceWorker {
            queue: Arc::new((Mutex::new(PendingQueue::default()), Condvar::new())),
            thread: Mutex::new(None),
            timed_out: AtomicBool::new(false),
        };
        worker.enqueue_update(key().0, key().1, append("d"), None);
        worker.enqueue(key().0, key().1, b"whole".to_vec(), None);
        {
            let (lock, _) = &*worker.queue;
            lock.lock().unwrap().shutdown = true;
        }
        worker_loop(&worker.queue);
        assert_eq!(fs::read(&file).unwrap(), b"whole");
    }

    #[test]
    fn each_failure_is_told_to_its_own_callbacks_only() {
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let tell = |name: &'static str| -> Option<ErrorCallback> {
            let told = told.clone();
            Some(Box::new(move |_| told.lock().unwrap().push(name)))
        };
        let worker = PersistenceWorker::held();
        let key = || (dir.path().to_path_buf(), "state.json".to_owned());

        // Whole bytes, then an update that fails and one that is written:
        // only the update that failed is told.
        worker.enqueue(key().0, key().1, b"a".to_vec(), tell("bytes"));
        worker.enqueue_update(
            key().0,
            key().1,
            Box::new(|| Err(io::Error::other("cannot make it"))),
            tell("failed update"),
        );
        worker.enqueue_update(
            key().0,
            key().1,
            Box::new(|| Ok(b"b".to_vec())),
            tell("written update"),
        );
        worker.drain();
        assert_eq!(*told.lock().unwrap(), ["failed update"]);
        assert_eq!(fs::read(dir.path().join("state.json")).unwrap(), b"b");

        // Whole bytes that fail are told to every callback of the bytes
        // coalesced into them, and an update after them to its own.
        told.lock().unwrap().clear();
        let file_as_dir = dir.path().join("not_a_dir");
        fs::write(&file_as_dir, b"file").unwrap();
        let bad = || (file_as_dir.clone(), "bad.json".to_owned());
        worker.enqueue(bad().0, bad().1, b"1".to_vec(), tell("first bytes"));
        worker.enqueue(bad().0, bad().1, b"2".to_vec(), tell("second bytes"));
        worker.enqueue_update(
            bad().0,
            bad().1,
            Box::new(|| Ok(b"3".to_vec())),
            tell("update after them"),
        );
        worker.drain();
        assert_eq!(
            *told.lock().unwrap(),
            ["first bytes", "second bytes", "update after them"]
        );
    }

    #[test]
    fn a_held_worker_writes_when_drained_flushed_or_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        let worker = Arc::new(PersistenceWorker::held());
        let put = |name: &str, bytes: &[u8]| {
            worker.enqueue(
                dir.path().to_path_buf(),
                name.to_owned(),
                bytes.to_vec(),
                None,
            );
        };
        put("a.json", b"a1");
        put("a.json", b"a2");
        let confirmed =
            worker.write_confirmed(dir.path().to_path_buf(), "b.json".to_owned(), b"b".to_vec());
        assert_eq!(
            worker.queued(),
            [
                QueuedFile {
                    file_name: "a.json".to_owned(),
                    bytes: true,
                    updates: 0
                },
                QueuedFile {
                    file_name: "b.json".to_owned(),
                    bytes: true,
                    updates: 0
                },
            ],
            "held, and coalesced as the thread's queue is"
        );
        assert!(!file("a.json").exists());

        worker.drain();
        assert!(worker.queued().is_empty());
        assert_eq!(fs::read(file("a.json")).unwrap(), b"a2");
        assert!(block_on(confirmed).is_ok(), "the waiter is answered");

        put("c.json", b"c");
        assert!(block_on(worker.flush_async(Duration::from_secs(2))));
        assert_eq!(fs::read(file("c.json")).unwrap(), b"c");

        put("d.json", b"d");
        drop(worker);
        assert_eq!(fs::read(file("d.json")).unwrap(), b"d");
    }

    #[test]
    fn write_confirmed_barriers_and_propagates_errors() {
        let dir = tempfile::tempdir().unwrap();
        let worker = Arc::new(PersistenceWorker::start().unwrap());

        let ok = block_on(worker.write_confirmed(
            dir.path().to_path_buf(),
            "ok.json".to_owned(),
            br#"{"ok":true}"#.to_vec(),
        ));
        assert!(ok.is_ok());
        assert_eq!(
            fs::read(dir.path().join("ok.json")).unwrap(),
            br#"{"ok":true}"#
        );

        // Parent path is an existing regular file => atomic write fails and error propagates.
        let file_as_dir = dir.path().join("not_a_dir");
        fs::write(&file_as_dir, b"file").unwrap();
        let err_cb = Arc::new(AtomicBool::new(false));
        let err_flag = err_cb.clone();
        worker.enqueue(
            file_as_dir.clone(),
            "bad.json".to_owned(),
            b"data".to_vec(),
            Some(Box::new(move |_| {
                err_flag.store(true, AtomicOrdering::SeqCst);
            })),
        );
        let res =
            block_on(worker.write_confirmed(file_as_dir, "bad2.json".to_owned(), b"data".to_vec()));
        assert!(res.is_err());
        assert!(block_on(worker.flush_async(Duration::from_secs(2))));
        assert!(err_cb.load(AtomicOrdering::SeqCst));
    }
}
