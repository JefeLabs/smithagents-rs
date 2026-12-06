//! What the app logs of monitors and alerts: ids and counts, a refusal's
//! status and code, and nothing a monitor or a service said (a monitor's
//! label, an alert's message, a note, a record's title, a refusal's
//! sentence). Flows so far: the watch's read that loads them, a read the
//! daemon refuses with a sentence that names a value, and a raised alert told
//! (Task 4: its id and level are logged, its message and its monitor's label
//! are not). Later tasks of the plan add their steps: a change and a
//! refusal (Task 7), a saved monitor (Task 10).
//! Headless (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own, so it hears every line the app writes on any thread. No failure
//! message here prints the log: it is what is searched.

mod common;

use std::io;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::monitors::{alert, alert_id, event, monitor, FakeMonitors, FakeNotifier};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, WindowHandle};
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::ShellOptions;
use smithagents_app::views::alerts_watch::TELL_WINDOW;
use smithagents_core::event::EventKind;
use smithagents_core::monitor::{Alert, AlertRecord, Monitor};

/// Values no log line may hold. Every fixture of this file is built from them.
const NEVER: [&str; 7] = [
    "SECRET-LABEL",
    "SECRET-MESSAGE",
    "SECRET-NOTE",
    "SECRET-TITLE",
    "SECRET-REFUSAL",
    "SECRET-FILTER",
    "SECRET-TEMPLATE",
];

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        let bytes = self
            .0
            .lock()
            .unwrap_or_else(|e| panic!("the capture is poisoned: {e}"));
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|e| io::Error::other(e.to_string()))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Monitor `m1`, every text of it one of [`NEVER`].
fn secret_monitor() -> Monitor {
    let mut m = monitor("m1");
    m.label = NEVER[0].into();
    m.notes = vec![NEVER[2].into()];
    m.filter = serde_json::json!({"title": NEVER[5]});
    m.message = Some(NEVER[6].into());
    m.open_alerts = 1;
    m
}

/// Alert `n` of `m1`, every text of it one of [`NEVER`].
fn secret_alert(n: u32) -> Alert {
    let mut a = alert(n, "m1");
    a.message = NEVER[1].into();
    a.record = Some(AlertRecord {
        plugin_id: "github".into(),
        resource: "pulls".into(),
        id: "42".into(),
        title: NEVER[3].into(),
    });
    a
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_log_holds_counts_and_codes_and_nothing_a_monitor_said(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    cx.update(|cx| cx.set_reduce_motion(true));

    let fake = Rc::new(FakeMonitors::default());
    fake.answer_monitors(Ok(vec![secret_monitor()]));
    fake.answer_open_alerts(Ok(vec![secret_alert(1), secret_alert(2)]));
    let notifier = Rc::new(FakeNotifier::default());
    let mut options = ShellOptions {
        monitor_commands: Some(fake.clone()),
        command_timeout: Some(Duration::from_millis(200)),
        notifier: Some(notifier.clone()),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    frame(cx, window);

    // Step 1 (Task 3): a read that loads them, then one the daemon refuses
    // with a sentence that names a value.
    fake.answer_monitors(Err(FakeMonitors::api_error(500, "internal", NEVER[4])));
    fake.answer_open_alerts(Ok(vec![secret_alert(3)]));
    let watch = shell.read_with(cx, |shell, _| shell.alerts_watch().clone());
    watch.update(cx, |watch, cx| watch.read_again(cx));
    frame(cx, window);

    let log = captured.text();
    // The capture works, and the read's counts are in it.
    assert!(log.contains("alerts read"), "no line says an alert read");
    assert!(
        log.contains("monitors=1"),
        "the read's count of monitors is not logged"
    );
    assert!(
        log.contains("alerts=2"),
        "the read's count of alerts is not logged"
    );
    // The refusal is there by its status and code.
    assert!(
        log.contains("500 internal"),
        "the refusal's code is not logged"
    );

    // Step 2 (Task 4): a raised alert told. A good read makes the lists
    // known again, then one raise whose message and monitor's label are
    // secrets: the status bar and the notification carry them, the log holds
    // the alert's id and level only.
    fake.answer_monitors(Ok(vec![secret_monitor()]));
    fake.answer_open_alerts(Ok(vec![secret_alert(1)]));
    watch.update(cx, |watch, cx| watch.read_again(cx));
    frame(cx, window);
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(event(1, EventKind::AlertRaised(secret_alert(9))), cx);
    });
    frame(cx, window);
    cx.executor().advance_clock(TELL_WINDOW);
    frame(cx, window);
    let posted = notifier.posted();
    assert_eq!(posted.len(), 1, "the raised alert was not told");
    assert!(
        posted[0].body.contains(NEVER[1]) && posted[0].title.contains(NEVER[0]),
        "the notification does not carry what the alert said"
    );
    let log = captured.text();
    assert!(
        log.contains("alert told") && log.contains(&alert_id(9).to_string()),
        "the told alert's id is not logged"
    );
    assert!(log.contains("level=Warn"), "the told level is not logged");
    for value in NEVER {
        assert!(!log.contains(value), "the log holds a value it must not");
    }
}
