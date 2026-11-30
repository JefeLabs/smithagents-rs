//! A capture of the logs: every line of one thread, at every level.

use std::io;
use std::sync::{Arc, Mutex};

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
pub struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    /// Everything written so far.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Every log line of this thread, at every level, until the guard is
/// dropped: a subscriber at TRACE writing to a buffer, set with
/// `tracing::subscriber::set_default`. For a current-thread test (whose
/// runtime's tasks run on its thread) alone in its test binary: tracing
/// keeps whether a log statement is enabled in one cache for the whole
/// process, so another test of the same process could find a statement
/// switched off.
pub fn log_capture() -> (tracing::subscriber::DefaultGuard, Captured) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    (tracing::subscriber::set_default(subscriber), captured)
}
