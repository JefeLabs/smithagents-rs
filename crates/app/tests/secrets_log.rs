//! What the Settings pane's Secrets section logs: never a variable's name,
//! a reference, a label, a program, a state's sentence, the daemon's
//! warning, a refusal's text, what a question or a line under a field says,
//! or anything the owner typed (for a Workspace whose runtime is another
//! machine all of it is that machine's, and the app's log is a file on the
//! owner's disk), through the section coming into view, a check that
//! succeeds, one the daemon refuses, one that never answers and one the lost
//! link gives up, then a form opened and cancelled, the open form's Change
//! pressed again, a Save that succeeds (an agent's variable and a plugin's
//! secret), a new variable's Name that is already listed, a Save the daemon
//! refuses, one that never answers, Remove's question cancelled, a Remove
//! that succeeds and one refused, each asked first, and a plugin's command
//! entry removed through its question; then a start and a polish pass
//! refused because the agent's environment does not resolve and a plugin
//! waiting for a secret, each with its "Open Settings, Secrets" pressed.
//! Headless (`#[gpui_kit::test]`): no daemon, no real window.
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

use common::intents::{intent, FakeIntents, IntentCall};
use common::secrets::{
    api_error, command, env, prov, variable, warned_overview, FakeSecrets, SecretCall, SecretReply,
    DAEMON_WARNING,
};
use common::tools::{right_tool_status, with_state, FakeTools};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::secrets_vm::RowTarget;
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::view_models::SettingsSection;
use smithagents_app::views::intents::{
    intent_card_id, DETAIL_BACK_ID, POLISH_SECRETS_ID, SEND_ID, START_ERROR_SECRETS_ID,
};
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::settings::{
    secret_change_id, secret_remove_id, section_header_id, ADD_VARIABLE_ID, POINTS_TO_ID,
    SECRETS_CHECK_ID, SECRET_CANCEL_ID, SECRET_FIELD_INPUT_ID, SECRET_NAME_INPUT_ID,
    SECRET_NAME_PROBLEM_ID, SECRET_REMOVE_CANCEL_ID, SECRET_REMOVE_CONFIRM_ID, SECRET_SAVE_ID,
};
use smithagents_app::views::tool_view::TOOL_SECRETS_ID;
use smithagents_core::intent::{IntentState, Phase};
use smithagents_core::plugin::PluginState;
use smithagents_core::secrets::{
    PointerInput, SecretOrigin, SecretState, SecretStatus, SecretsOverview,
};

/// How long a command may go unanswered in this test.
const TIMEOUT: Duration = Duration::from_millis(200);

/// The made-up variable pasted in, its reference and the daemon's refusal
/// of it, and the program GitHub's token comes from: each holds "5ecret".
const PASTED: &str = "A1_PASTED_5ecret_NAME";
const PASTED_REFERENCE: &str = "team/5ecret-ref";
const PROGRAM: &str = "/opt/a1/bin/5ecret-gh";
const REFUSAL: &str = "secrets.toml cannot be used: agent_env.A1_PASTED_5ecret_NAME: \
                       the name is reserved";

/// What the owner types into the form, each made up and holding "5ecret": a
/// reference typed and cancelled, a reference saved, a variable's name as
/// a plugin's pointer, a new variable's name and its pointer.
const TYPED_CANCELLED: &str = "team/5ecret-cancelled";
const TYPED_REFERENCE: &str = "team/5ecret-typed";
const TYPED_PLUGIN_POINTER: &str = "SMITHAGENTS_SECRET_A1_5ecret_JIRA";
const TYPED_NAME: &str = "A1_TYPED_5ecret_NAME";
const TYPED_POINTER: &str = "SMITHAGENTS_SECRET_A1_5ecret_X";
const TYPED: [&str; 5] = [
    TYPED_CANCELLED,
    TYPED_REFERENCE,
    TYPED_PLUGIN_POINTER,
    TYPED_NAME,
    TYPED_POINTER,
];

/// The daemon's refusals of the form's commands, naming what was typed.
const NAME_REFUSAL: &str = "A1_TYPED_5ecret_NAME cannot be an agent's variable: the name \
                            is the daemon's";
const REMOVE_REFUSAL: &str = "There is no variable A1_PASTED_5ecret_NAME in secrets.toml";

/// The daemon's sentences when the agent's environment does not resolve, as
/// a start error and a failed polish pass hold them, and a plugin's state
/// while its secret does not resolve: each names a variable holding
/// "5ecret".
const START_REFUSAL: &str = "could not start the agent: the agent's environment could not be \
                             put together: A1_PASTED_5ecret_NAME (Fake Vault is not signed \
                             in). See Settings, Secrets.";
const POLISH_REFUSAL: &str = "polish pass 1 could not start: the agent's environment could \
                              not be put together: A1_POLISH_5ecret_NAME (Fake Vault is not \
                              signed in). See Settings, Secrets.";
const PLUGIN_WAITS: &str = "token: SMITHAGENTS_SECRET_A1_5ecret_NOTES is not set";

/// What the overview and the refusal hold that is not the plugins' ids or
/// their keys: none of it may be in the log.
const NEVER_LOGGED: [&str; 19] = [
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
    "GitHub",
    "Jira",
    "GitHub sign-in",
    "Jira sign-in",
    "Device configuration",
    "GitHub CLI",
    "is not signed in",
    "the name is reserved",
    "gihub",
];

/// What Remove's question and the lines under the form's fields say: none
/// of it may be in the log either (a question names its row).
const SAID_ON_SCREEN: [&str; 5] = [
    "will no longer",
    "sign-in the daemon itself has",
    "cannot write a command pointer",
    "is already a variable",
    "Never the secret itself",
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

/// The design's overview with the daemon's warning, one more variable
/// pasted in, pointing at Fake Vault, and GitHub's token from a command.
fn overview() -> SecretsOverview {
    let mut overview = warned_overview();
    overview
        .agent_env
        .push(variable(PASTED, prov("fake-vault", PASTED_REFERENCE)));
    overview.plugins[1].secrets[0].origin = command(PROGRAM, 2);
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
    // A question closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));

    let fake = Rc::new(FakeSecrets::default());
    let intents = Rc::new(FakeIntents::default());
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
            intent_commands: Some(intents.clone()),
            tool_commands: Some(Rc::new(FakeTools::default())),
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
    // The two checks given up take their answers; nothing hears them.
    fake.answer(SecretReply::Overview(overview()));
    fake.answer(SecretReply::Overview(overview()));
    dispatch(
        cx,
        window,
        &state,
        Action::ConnectionChanged(Connection::Connected),
    );

    // A form opened, typed into and cancelled.
    let gh = RowTarget::Variable {
        name: "GH_TOKEN".into(),
    };
    click(cx, window, secret_change_id(&gh));
    type_into(cx, window, SECRET_FIELD_INPUT_ID, TYPED_CANCELLED);
    // Its Change again: the open form keeps what was typed.
    click(cx, window, secret_change_id(&gh));
    click(cx, window, SECRET_CANCEL_ID);

    // A Save that succeeds: the pasted variable, a reference typed.
    let pasted = RowTarget::Variable {
        name: PASTED.into(),
    };
    click(cx, window, secret_change_id(&pasted));
    type_into(cx, window, SECRET_FIELD_INPUT_ID, TYPED_REFERENCE);
    click(cx, window, SECRET_SAVE_ID);
    fake.answer(SecretReply::Variable(variable(
        PASTED,
        prov("fake-vault", TYPED_REFERENCE),
    )));
    frame(cx, window);

    // A plugin's secret saved: a variable's name as its pointer.
    let jira = RowTarget::Plugin {
        plugin_id: "jira".into(),
        key: "token".into(),
    };
    click(cx, window, secret_change_id(&jira));
    choose(cx, window, "A variable of the daemon");
    type_into(cx, window, SECRET_FIELD_INPUT_ID, TYPED_PLUGIN_POINTER);
    click(cx, window, SECRET_SAVE_ID);
    fake.answer(SecretReply::Status(SecretStatus {
        key: "token".into(),
        label: "Jira sign-in".into(),
        help: None,
        origin: env(TYPED_PLUGIN_POINTER),
        state: SecretState::Unchecked,
        message: None,
        checked_at: None,
        git_hosts: Vec::new(),
    }));
    frame(cx, window);

    // A new variable's Name that is already listed: the line under it holds
    // the name. Then one the daemon refuses, and one Save that never
    // answers.
    click(cx, window, ADD_VARIABLE_ID);
    type_into(cx, window, SECRET_NAME_INPUT_ID, PASTED);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(SECRET_NAME_PROBLEM_ID).is_some());
    })
    .unwrap();
    type_into(cx, window, SECRET_NAME_INPUT_ID, TYPED_NAME);
    type_into(cx, window, SECRET_FIELD_INPUT_ID, TYPED_POINTER);
    fake.queue(SecretReply::Failed(api_error(
        400,
        "invalid_variable",
        NAME_REFUSAL,
    )));
    click(cx, window, SECRET_SAVE_ID);
    click(cx, window, SECRET_SAVE_ID);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);
    click(cx, window, SECRET_CANCEL_ID);
    fake.answer(SecretReply::Failed(api_error(
        400,
        "invalid_variable",
        NAME_REFUSAL,
    )));
    frame(cx, window);

    // Remove's question cancelled; a Remove that succeeds, and one refused,
    // each asked first.
    let gateway = RowTarget::Variable {
        name: "GATEWAY_URL".into(),
    };
    click(cx, window, secret_remove_id(&gateway));
    click(cx, window, SECRET_REMOVE_CANCEL_ID);
    fake.queue(SecretReply::Removed);
    click(cx, window, secret_remove_id(&gateway));
    click(cx, window, SECRET_REMOVE_CONFIRM_ID);
    fake.queue(SecretReply::Failed(api_error(
        404,
        "variable_not_found",
        REMOVE_REFUSAL,
    )));
    click(cx, window, secret_remove_id(&pasted));
    click(cx, window, SECRET_REMOVE_CONFIRM_ID);
    // GitHub's command entry, through its question.
    let github = RowTarget::Plugin {
        plugin_id: "github".into(),
        key: "token".into(),
    };
    fake.queue(SecretReply::Status(SecretStatus {
        key: "token".into(),
        label: "GitHub sign-in".into(),
        help: None,
        origin: SecretOrigin::None,
        state: SecretState::Unchecked,
        message: None,
        checked_at: None,
        git_hosts: Vec::new(),
    }));
    click(cx, window, secret_remove_id(&github));
    click(cx, window, SECRET_REMOVE_CONFIRM_ID);

    let typed_pointer = |name: &str| PointerInput::Env { name: name.into() };
    assert_eq!(
        fake.calls.borrow()[5..],
        [
            SecretCall::SetVariable {
                name: PASTED.into(),
                pointer: PointerInput::Provider {
                    provider: "fake-vault".into(),
                    reference: TYPED_REFERENCE.into(),
                },
            },
            SecretCall::SetPlugin {
                plugin_id: "jira".into(),
                key: "token".into(),
                pointer: typed_pointer(TYPED_PLUGIN_POINTER),
            },
            SecretCall::SetVariable {
                name: TYPED_NAME.into(),
                pointer: typed_pointer(TYPED_POINTER),
            },
            SecretCall::SetVariable {
                name: TYPED_NAME.into(),
                pointer: typed_pointer(TYPED_POINTER),
            },
            SecretCall::RemoveVariable {
                name: "GATEWAY_URL".into(),
            },
            SecretCall::RemoveVariable {
                name: PASTED.into(),
            },
            SecretCall::RemovePlugin {
                plugin_id: "github".into(),
                key: "token".into(),
            },
        ]
    );

    // A Send refused because the agent's environment does not resolve, the
    // daemon's copy holding it as the start error, and its button pressed.
    let complete = intent("fix-zoom", IntentState::Complete, Phase::Review);
    let failed_pass = intent(
        "tidy-up",
        IntentState::Draft,
        Phase::Failed {
            pass: 1,
            message: POLISH_REFUSAL.into(),
        },
    );
    dispatch(
        cx,
        window,
        &state,
        Action::IntentsLoaded(vec![complete.clone(), failed_pass.clone()]),
    );
    click(cx, window, RailEntry::Intents.element_id());
    click(cx, window, intent_card_id(complete.id));
    intents.queue(Err(FakeIntents::api_error(
        409,
        "agent_env_unresolved",
        START_REFUSAL,
    )));
    click(cx, window, SEND_ID);
    let mut refused = complete.clone();
    refused.last_start_error = Some(START_REFUSAL.into());
    refused.updated_at += chrono::Duration::minutes(1);
    dispatch(cx, window, &state, Action::IntentUpserted(refused));
    click(cx, window, START_ERROR_SECRETS_ID);

    // A polish pass refused for it, and its button pressed.
    click(cx, window, RailEntry::Intents.element_id());
    click(cx, window, DETAIL_BACK_ID);
    click(cx, window, intent_card_id(failed_pass.id));
    click(cx, window, POLISH_SECRETS_ID);

    // A plugin waiting for a secret, and its tool's button pressed.
    let plugins = vec![with_state(
        right_tool_status(),
        PluginState::NeedsAuth {
            missing: vec!["token".into()],
            message: PLUGIN_WAITS.into(),
        },
    )];
    let tools = plugins.iter().flat_map(|p| p.tools.clone()).collect();
    dispatch(cx, window, &state, Action::PluginsLoaded { plugins, tools });
    click(cx, window, tool_button_id("notes:recent"));
    click(cx, window, TOOL_SECRETS_ID);

    // Each button only routed: the section came into view each time and
    // read the overview, and the one intent command was the Send.
    assert_eq!(
        fake.calls.borrow()[12..],
        [
            SecretCall::Refresh,
            SecretCall::Refresh,
            SecretCall::Refresh
        ]
    );
    assert_eq!(*intents.calls.borrow(), [IntentCall::Send(complete.id)]);

    let log = captured.text();
    // The capture hears the section: its lines, with a refusal's status
    // and code, and the lines that prove the timeout and the lost link ran.
    for line in [
        "checking the secrets",
        "cannot check the secrets",
        "cannot read the secrets again",
        "daemon answered 409 secrets_file_unusable",
        "the daemon is still checking the secrets after the command timeout",
        "the connection dropped while a secrets command waited",
        "setting an agent variable",
        "setting a plugin's secret",
        "the secret's pointer is set",
        "cannot set the secret's pointer",
        "daemon answered 400 invalid_variable",
        "the daemon did not answer a secrets edit in time",
        "removing an agent variable",
        "the secret's pointer is removed",
        "cannot remove the secret's pointer",
        "daemon answered 404 variable_not_found",
        "the secrets form opened",
        "the secrets form is cancelled",
        "the secrets form is open already",
        "asking before a secret's pointer is removed",
        "the removal of a secret's pointer is confirmed",
        "removing a plugin's secret",
        "intent command failed: daemon answered 409 agent_env_unresolved",
        "opening Settings, Secrets",
        START_ERROR_SECRETS_ID,
        POLISH_SECRETS_ID,
        TOOL_SECRETS_ID,
        "settings focus requested",
    ] {
        assert!(log.contains(line), "the log holds {line:?}");
    }
    assert!(!log.contains(DAEMON_WARNING), "the log holds the warning");
    assert!(!log.contains(REFUSAL), "the log holds the refusal");
    assert!(!log.contains(NAME_REFUSAL), "the log holds a refusal");
    assert!(!log.contains(REMOVE_REFUSAL), "the log holds a refusal");
    for refusal in [START_REFUSAL, POLISH_REFUSAL, PLUGIN_WAITS] {
        assert!(!log.contains(refusal), "the log holds a refusal");
    }
    assert!(
        !log.contains("See Settings, Secrets."),
        "the log holds a refusal"
    );
    assert!(
        !log.contains("could not be put together"),
        "the log holds a refusal"
    );
    for text in NEVER_LOGGED
        .into_iter()
        .chain(TYPED)
        .chain(SAID_ON_SCREEN)
        .chain([PROGRAM])
    {
        assert!(!log.contains(text), "the log holds {text:?}");
    }
}

/// Types `text` into the field `id` in place of what it holds.
fn type_into(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str, text: &str) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.press("cmd-a", cx);
        window.press("backspace", cx);
        window.input(text, cx);
    })
    .unwrap();
    frame(cx, window);
}

/// Clicks the choice labelled `label` of the form's "Points to".
fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, label: &str) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let target = window.within(POINTS_TO_ID).find_by_label(label);
        window
            .within(POINTS_TO_ID)
            .click(target.path().last().unwrap().clone(), cx);
    })
    .unwrap();
    frame(cx, window);
}
