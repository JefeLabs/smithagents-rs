//! What a test's thread logs, for the tests that check a line was written,
//! or that no line holds a value.
//!
//! One subscriber serves the whole test binary, set once: a second
//! `set_global_default` would panic, so every test of the crate's own
//! modules captures through this one.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

thread_local! {
    /// Where this thread's log lines go while a test captures them.
    static CAPTURING: RefCell<Option<Log>> = const { RefCell::new(None) };
}

/// The lines logged on a test's thread while its [`Capturing`] lives (a
/// `#[tokio::test]` runs the code under test on its thread).
#[derive(Clone, Default)]
pub(crate) struct Log(Arc<Mutex<Vec<u8>>>);

/// Writes to the capture of the thread it is on, if there is one.
struct ThreadLog;

impl std::io::Write for ThreadLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        // This subscriber serves every test of the binary: a line logged
        // while a thread's locals are torn down is dropped, not a panic that
        // would end the whole run.
        let _ = CAPTURING.try_with(|capturing| {
            if let Some(log) = &*capturing.borrow() {
                log.0.lock().unwrap().extend_from_slice(bytes);
            }
        });
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Ends the thread's capture when dropped.
pub(crate) struct Capturing;

impl Drop for Capturing {
    fn drop(&mut self) {
        let _ = CAPTURING.try_with(|capturing| *capturing.borrow_mut() = None);
    }
}

impl Log {
    /// Captures what this thread logs at `info` and above (what the daemon
    /// writes) until the guard is dropped.
    ///
    /// A subscriber set for one thread is not enough while tests run side
    /// by side: `tracing` remembers per log line whether anyone listens, and
    /// a line another thread reaches first is remembered as unheard.
    pub(crate) fn capture() -> (Log, Capturing) {
        static SUBSCRIBER: OnceLock<()> = OnceLock::new();
        SUBSCRIBER.get_or_init(|| {
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::INFO)
                .with_writer(|| ThreadLog)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .expect("no other test of this binary sets a global subscriber");
        });
        // Lines reached before the subscriber was set are asked about again.
        tracing::callsite::rebuild_interest_cache();
        let log = Log::default();
        CAPTURING.with(|capturing| *capturing.borrow_mut() = Some(log.clone()));
        (log, Capturing)
    }

    /// The lines logged that contain `text`.
    pub(crate) fn lines(&self, text: &str) -> Vec<String> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .filter(|line| line.contains(text))
            .map(str::to_owned)
            .collect()
    }
}

/// Writes a line through [`ThreadLog`] when dropped, and sends whether the
/// thread's capture was already torn down and whether the write went
/// through without a panic.
struct WritesWhenDropped(std::sync::mpsc::Sender<(bool, bool)>);

impl Drop for WritesWhenDropped {
    fn drop(&mut self) {
        let capture_gone = CAPTURING.try_with(|_| ()).is_err();
        let wrote = std::panic::catch_unwind(|| {
            std::io::Write::write(&mut ThreadLog, b"logged at the thread's end\n").is_ok()
        })
        .unwrap_or(false);
        let _ = self.0.send((capture_gone, wrote));
    }
}

#[test]
fn a_line_logged_while_a_threads_locals_are_torn_down_is_dropped() {
    thread_local! {
        static LAST: RefCell<Option<WritesWhenDropped>> = const { RefCell::new(None) };
    }
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // A thread's locals are torn down newest first: the capture, then
        // the line that writes at its drop.
        LAST.with(|last| *last.borrow_mut() = Some(WritesWhenDropped(sent)));
        CAPTURING.with(|capturing| capturing.borrow_mut().take());
    })
    .join()
    .unwrap();
    let (capture_gone, wrote) = received.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(
        capture_gone,
        "the line is written after the capture is gone"
    );
    assert!(wrote, "the line is dropped, not a panic");
}
