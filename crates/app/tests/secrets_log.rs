//! What the Settings pane's Secrets section logs: never a variable's name,
//! a reference, a label, a state's sentence, the daemon's warning or a
//! refusal's text (for a Workspace on another machine all of it is that
//! machine's, and the app's log is a file on the owner's disk), through the
//! section coming into view, a check that succeeds, one the daemon refuses,
//! one that never answers and one the lost link gives up. Headless
//! (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own, so it hears every line the app writes on any thread. No failure
//! message here prints the log: it is what is searched for the secrets.

mod common;

use std::io;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::secrets::{
    api_error, prov, variable, warned_overview, FakeSecrets, SecretCall, SecretReply,
    DAEMON_WARNING,
};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_app::view_models::SettingsSection;
use smithagents_app::views::settings::{section_header_id, SECRETS_CHECK_ID};
use smithagents_core::secrets::SecretsOverview;

/// How long a command may go unanswered in this test.
const TIMEOUT: Duration = Duration::from_millis(200);

/// The made-up variable pasted in, its reference and the daemon's refusal
/// of it: each holds "5ecret".
const PASTED: &str = "A1_PASTED_5ecret_NAME";
const PASTED_REFERENCE: &str = "team/5ecret-ref";
const REFUSAL: &str = "secrets.toml cannot be used: agent_env.A1_PASTED_5ecret_NAME: \
                       the name is reserved";

/// What the overview and the refusal hold that is not the plugins' ids or
/// their keys: none of it may be in the log.
const NEVER_LOGGED: [&str; 17] = [
    "5ecret",
    "GH_TOKEN",
    "NPM_TOKEN",
    "GATEWAY_URL",
    "A1_GATEWAY_URL",
    "SMITHAGENTS_SECRET_WORK_NPM",
    "SMITHAGENTS_SECRET_FAKE_VAULT__CONFIG",
    "team/github-token",
    "team/jira-token",
    "Fake Vault",
    "GitHub sign-in",
    "Jira sign-in",
    "Device configuration",
    "GitHub CLI",
    "is not signed in",
    "the name is reserved",
    "gihub",
];

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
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

/// The design's overview with the daemon's warning, and one more variable
/// pasted in, pointing at Fake Vault.
fn overview() -> SecretsOverview {
    let mut overview = warned_overview();
    overview
        .agent_env
        .push(variable(PASTED, prov("fake-vault", PASTED_REFERENCE)));
    overview
}

fn refused() -> SecretReply {
    SecretReply::Failed(api_error(409, "secrets_file_unusable", REFUSAL))
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    frame(cx, window);
}

fn dispatch(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    state: &Entity<ShellState>,
    action: Action,
) {
    state.update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, window);
}

#[gpui_kit::test]
fn the_secrets_section_logs_no_name_no_reference_and_no_sentence(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("the one subscriber");

    let fake = Rc::new(FakeSecrets::default());
    let home = tempfile::tempdir().unwrap();
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model.apply(Action::SecretsLoaded(overview()));
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            secret_commands: Some(fake.clone()),
            app_state: Some(AppStateStore::new(home.path())),
            command_timeout: Some(TIMEOUT),
            ..Default::default()
        },
        (1200., 2600.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    let header = section_header_id(SettingsSection::Secrets);

    // The section comes into view again; the daemon refuses the read.
    click(cx, window, header.clone());
    click(cx, window, header);
    fake.answer(refused());
    frame(cx, window);

    // A check that succeeds, the overview reaching the model.
    click(cx, window, SECRETS_CHECK_ID);
    fake.answer(SecretReply::Overview(overview()));
    frame(cx, window);
    dispatch(cx, window, &state, Action::SecretsLoaded(overview()));

    // A check the daemon refuses.
    fake.queue(refused());
    click(cx, window, SECRETS_CHECK_ID);

    // A check that never answers.
    click(cx, window, SECRETS_CHECK_ID);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);

    // A check waiting when the link is lost.
    click(cx, window, SECRETS_CHECK_ID);
    dispatch(
        cx,
        window,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        *fake.calls.borrow(),
        [
            SecretCall::Refresh,
            SecretCall::Check,
            SecretCall::Check,
            SecretCall::Check,
            SecretCall::Check,
        ]
    );

    let log = captured.text();
    // The capture hears the section: its lines, with a refusal's status
    // and code.
    for line in [
        "checking the secrets",
        "cannot check the secrets",
        "cannot read the secrets again",
        "daemon answered 409 secrets_file_unusable",
    ] {
        assert!(log.contains(line), "the log holds {line:?}");
    }
    assert!(!log.contains(DAEMON_WARNING), "the log holds the warning");
    assert!(!log.contains(REFUSAL), "the log holds the refusal");
    for text in NEVER_LOGGED {
        assert!(!log.contains(text), "the log holds {text:?}");
    }
}
