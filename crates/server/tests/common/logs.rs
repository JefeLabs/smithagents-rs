//! What a test binary logs, for the tests that search the log for what must
//! never be in it.

use std::sync::{Arc, Mutex, OnceLock};

/// Captured log output.
#[derive(Clone, Default)]
pub struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Logs {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }

    /// The lines that hold every one of `texts`.
    pub fn lines_with(&self, texts: &[&str]) -> Vec<String> {
        self.text()
            .lines()
            .filter(|line| texts.iter().all(|text| line.contains(text)))
            .map(str::to_owned)
            .collect()
    }
}

/// Everything this test binary logs from the moment a test first asks, from
/// every test and every thread, at every level. Global on purpose: a
/// subscriber set for one thread misses events whose call site another
/// test's thread reached first, and a line logged off the test's thread (a
/// request's task, a turn's, a polish job's, a start's, the scheduler's) is
/// seen too, so a search for what must never be logged covers the whole
/// log. The binary's only global subscriber.
pub fn logs() -> &'static Logs {
    static LOGS: OnceLock<Logs> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || sink.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("the only global subscriber");
        logs
    })
}
