//! What the sign-ins' rows log: never a label a person typed, an account's
//! email or organization, a folder or a path, a daemon's sentence or a
//! token, through Check now (refused), Check all (never answered), Check
//! every (changed), Sign in opened and Copy pressed, Sign out asked,
//! cancelled, confirmed and refused, and Try again answered. Headless
//! (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own. No failure message here prints the log: it is what is searched.
//! Later tasks add their own steps inside this one test.

mod common;

use std::io;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::intents::fixed_clock;
use common::page::{open_with, shell_state, type_into};
use common::root::{no_remote, offline_shells_with_sign_ins};
use common::secrets::api_error;
use common::sign_ins::{
    held, sign_ins_overview, FakeSignIns, SignInCall, SignInReply, PRIVATE_VALUES,
};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use serde_json::Value;
use smithagents_app::app_state::AppStateStore;
use smithagents_app::link::AssignError;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::ShellState;
use smithagents_app::views::settings::{
    interval_item_id, ASSIGN_FIELD_INPUT_ID, ASSIGN_HOW_ID, ASSIGN_SAVE_ID, SIGN_INS_CHECK_ALL_ID,
    SIGN_INS_INTERVAL_ID,
};
use smithagents_app::views::sign_ins::{
    assign_open_id, keep_it_id, renew_id, sign_in_check_id, sign_in_copy_id, sign_in_open_id,
    sign_out_cancel_id, sign_out_confirm_id, sign_out_open_id, try_again_id, SignInPlace,
};
use smithagents_app::views::workspaces::{CARD_SIGN_INS_ID, SIGN_INS_POPOVER_SETTINGS_ID};
use smithagents_core::agent::AgentProgram;
use smithagents_core::program::ProgramsStatus;
use smithagents_core::sign_ins::{SignInChoice, SignInHoldReason, SignInsOverview};

/// How long a command may go unanswered in this test.
const TIMEOUT: Duration = Duration::from_millis(200);

const CLAUDE: &str = "agents:claude_code";
const GITHUB: &str = "plugin:github";

/// What a person typed and what the daemon said, each made up and holding
/// "5ecret": none of it may be in the log.
const LABEL: &str = "Max 5ecret";
const FOLDER: &str = "/path/to/home/5ecret-folder/claude-config";
const CHECK_REFUSAL: &str = "The 5ecret sentence";
const SIGN_OUT_REFUSAL: &str = "The 5ecret sign-out sentence";
/// The variable the assignment points at: typed in the form, never logged.
const POINTER: &str = "SMITHAGENTS_SECRET_5ecret";
const NEVER_LOGGED: [&str; 8] = [
    "5ecret",
    "owner@example.com",
    "Example Org",
    "/path/to/home",
    "Max (personal)",
    "claude-config",
    "CLAUDE_CONFIG_DIR",
    "gh auth login",
];

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        match self.0.lock() {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(_) => panic!("the log's lock was poisoned"),
        }
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.0.lock() {
            Ok(mut kept) => kept.extend_from_slice(bytes),
            Err(_) => return Err(io::Error::other("the log's lock was poisoned")),
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The overview of the test: Claude Code's row with the label, the folder
/// and the account, held for a refusal; GitHub signed out.
fn overview() -> SignInsOverview {
    let mut overview = sign_ins_overview();
    overview.sign_ins[0] = held(overview.sign_ins[0].clone(), SignInHoldReason::Refused);
    if let Some(agents) = overview.sign_ins[0].agents.as_mut() {
        agents.label = Some(LABEL.into());
        agents.folder = Some(FOLDER.into());
    }
    overview
}

/// [`overview`] with Claude Code's token in Secrets: kept (`Secrets`) or
/// not kept (`Machine`).
fn with_the_token(choice: SignInChoice) -> SignInsOverview {
    let mut overview = overview();
    if let Some(agents) = overview.sign_ins[0].agents.as_mut() {
        agents.choice = choice;
        agents.variables = vec!["CLAUDE_CODE_OAUTH_TOKEN".to_owned()];
        agents.folder = None;
    }
    overview
}

/// Clicks the choice `label` of the radio group `group`.
fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, group: &'static str, label: &str) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let target = window.within(group).find_by_label(label);
        let id = target
            .path()
            .last()
            .cloned()
            .unwrap_or_else(|| panic!("no element for the choice"));
        window.within(group).click(id, cx);
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    frame(cx, window);
}

/// What the Assign form, Renew… and Keep it send and are refused: the
/// label, the pointer, the daemon's sentence and the variable's name stay
/// out of the log.
fn assignments(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    state: &Entity<ShellState>,
    fake: &Rc<FakeSignIns>,
) {
    let dispatch = |cx: &mut TestAppContext, overview: SignInsOverview| {
        state.update(cx, |state, cx| {
            state.dispatch(Action::SignInsLoaded(overview), cx)
        });
        frame(cx, window);
    };
    // Change… to a token: refused, then saved.
    click(cx, window, assign_open_id(CLAUDE));
    choose(cx, window, ASSIGN_HOW_ID, "A token from claude setup-token");
    type_into(cx, window, ASSIGN_FIELD_INPUT_ID, POINTER);
    fake.queue(SignInReply::AssignFailed(AssignError {
        done: 0,
        error: api_error(409, "some_code", CHECK_REFUSAL),
    }));
    click(cx, window, ASSIGN_SAVE_ID);
    fake.queue(SignInReply::Done);
    click(cx, window, ASSIGN_SAVE_ID);
    // The token is kept: Renew… sends its date.
    dispatch(cx, with_the_token(SignInChoice::Secrets));
    click(cx, window, renew_id(CLAUDE));
    fake.queue(SignInReply::AssignFailed(AssignError {
        done: 0,
        error: api_error(409, "some_code", CHECK_REFUSAL),
    }));
    click(cx, window, ASSIGN_SAVE_ID);
    fake.queue(SignInReply::Done);
    click(cx, window, ASSIGN_SAVE_ID);
    // Not kept: Keep it sends its label and date.
    dispatch(cx, with_the_token(SignInChoice::Machine));
    click(cx, window, keep_it_id(CLAUDE));
    fake.queue(SignInReply::AssignFailed(AssignError {
        done: 0,
        error: api_error(409, "some_code", CHECK_REFUSAL),
    }));
    click(cx, window, ASSIGN_SAVE_ID);
    fake.queue(SignInReply::Done);
    click(cx, window, ASSIGN_SAVE_ID);
    dispatch(cx, overview());
}

fn probing_status() -> ProgramsStatus {
    serde_json::from_value(serde_json::json!({
        "programs": [{
            "program": "claude_code", "plugin_id": null, "name": "Claude Code",
            "command": "claude", "state": "ok", "path": null, "version": null,
            "minimum": null, "installable": false, "install_url": null,
            "message": null, "checked_at": null,
            "hold": {"reason": "refused", "since": "2026-12-07T09:55:00Z",
                     "until": null, "probing": true}
        }],
        "git": {"state": "ok", "path": null, "version": null, "message": null,
                "checked_at": null}
    }))
    .unwrap_or_else(|e| panic!("not the daemon's programs: {e}"))
}

/// The shell with Settings open, connected and holding [`overview`], its
/// sign-in commands going to `fake`.
fn open_shell(
    cx: &mut TestAppContext,
    fake: &Rc<FakeSignIns>,
    home: &Path,
) -> (WindowHandle<Root>, Entity<ShellState>) {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model.apply(Action::SignInsLoaded(overview()));
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            sign_in_commands: Some(fake.clone()),
            app_state: Some(AppStateStore::new(home)),
            command_timeout: Some(TIMEOUT),
            clock: Some(fixed_clock("2026-12-07T10:00:00Z")),
            ..Default::default()
        },
        (1200., 2600.),
    );
    let state = shell.read_with(cx, |shell: &Shell, _| shell.state().clone());
    frame(cx, window);
    (window, state)
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("no frame: {e}"));
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    frame(cx, window);
}

/// The card's popover, in a root of its own (a second window): opened,
/// Check now in it (refused), then Settings….
fn the_cards_popover(cx: &mut TestAppContext) {
    let root_home = tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}"));
    let (shells, _, built) = offline_shells_with_sign_ins(root_home.path(), |_| vec![]);
    let (root_window, root) = open_with(
        cx,
        root_home.path(),
        Value::Null,
        no_remote(root_home.path()),
        shells,
        false,
    );
    shell_state(cx, &root).update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx);
        state.dispatch(Action::SignInsLoaded(overview()), cx);
    });
    frame(cx, root_window);
    click(cx, root_window, CARD_SIGN_INS_ID);
    let popover_fake = built.borrow()[0].clone();
    popover_fake.queue(SignInReply::Failed(api_error(
        409,
        "some_code",
        CHECK_REFUSAL,
    )));
    click(
        cx,
        root_window,
        sign_in_check_id(SignInPlace::Popover, GITHUB),
    );
    click(cx, root_window, SIGN_INS_POPOVER_SETTINGS_ID);
    assert_eq!(
        *popover_fake.calls.borrow(),
        [SignInCall::Check(Some(GITHUB.into()))]
    );
}

#[gpui_kit::test]
fn the_sign_ins_log_holds_no_label_account_folder_or_sentence(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    // A question closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));

    let fake = Rc::new(FakeSignIns::default());
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}"));
    let (window, state) = open_shell(cx, &fake, home.path());
    let place = SignInPlace::Settings;

    // Check now, refused with a sentence of the daemon's.
    fake.queue(SignInReply::Failed(api_error(
        409,
        "some_code",
        CHECK_REFUSAL,
    )));
    click(cx, window, sign_in_check_id(place, GITHUB));

    // Check all, never answered.
    click(cx, window, SIGN_INS_CHECK_ALL_ID);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);

    // Check every, changed.
    fake.queue(SignInReply::Done);
    click(cx, window, SIGN_INS_INTERVAL_ID);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window
            .within("popup-menu")
            .click(interval_item_id(Some(5)), cx)
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    frame(cx, window);

    // Sign in opened, Copy pressed.
    click(cx, window, sign_in_open_id(place, GITHUB));
    click(cx, window, sign_in_copy_id(place, GITHUB));

    // Sign out asked, cancelled, then confirmed and refused.
    let sign_out = sign_out_open_id(place, CLAUDE);
    click(cx, window, sign_out.clone());
    click(cx, window, sign_out_cancel_id(place, CLAUDE));
    click(cx, window, sign_out);
    fake.queue(SignInReply::Failed(api_error(
        409,
        "some_code",
        SIGN_OUT_REFUSAL,
    )));
    click(cx, window, sign_out_confirm_id(place, CLAUDE));

    // Try again, answered with a probe.
    fake.queue(SignInReply::Programs(Box::new(probing_status())));
    click(cx, window, try_again_id(place, CLAUDE));
    state.update(cx, |state, cx| {
        state.dispatch(Action::SignInsLoaded(overview()), cx)
    });
    frame(cx, window);

    assignments(cx, window, &state, &fake);

    the_cards_popover(cx);

    let calls = fake.calls.borrow().clone();
    assert_eq!(
        calls[..5],
        [
            SignInCall::Check(Some(GITHUB.into())),
            SignInCall::Check(None),
            SignInCall::Interval(Some(5)),
            SignInCall::SignOut(AgentProgram::ClaudeCode),
            SignInCall::TryAgain(AgentProgram::ClaudeCode),
        ]
    );
    // Then the assignment, Renew… and Keep it, each refused, then saved.
    assert_eq!(calls.len(), 11);
    assert!(calls[5..]
        .iter()
        .all(|call| matches!(call, SignInCall::Assign(_))));

    let log = captured.text();
    for line in [
        "a sign-in command failed: check daemon answered 409 some_code",
        "a sign-in command failed: sign out daemon answered 409 some_code",
        "opening a sign-in's steps",
        "copying a command",
        "asking before signing a program out",
        "signing a program out",
        "trying a program again",
        "a sign-in command failed: assign 0 daemon answered 409 some_code",
        "a sign-in command failed: renew 0 daemon answered 409 some_code",
        "a sign-in command failed: keep it 0 daemon answered 409 some_code",
        "opened the assign form",
        "opening the form of a sign-in's assignment",
        "opening the form that renews a sign-in",
        "opening the form that keeps a sign-in",
        "sending a sign-in assignment",
        "opening the Sign-ins popover",
        "closing the Sign-ins popover",
        "opening Settings, Sign-ins from the card's popover",
    ] {
        assert!(log.contains(line), "the log holds {line:?}");
    }
    for text in NEVER_LOGGED
        .into_iter()
        .chain(PRIVATE_VALUES)
        .chain([CHECK_REFUSAL, SIGN_OUT_REFUSAL])
    {
        assert!(!log.contains(text), "the log holds {text:?}");
    }
}
