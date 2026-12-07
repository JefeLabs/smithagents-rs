//! Headless checks of Settings -> Sign-ins: the runtime it is about, each of
//! the daemon's sign-ins as a row (its state, when it was checked, what
//! the program is assigned, the held lines), Check now, Check all and
//! Check every. Commands go to `FakeSignIns`, so no daemon runs; the
//! overview reaches the model as the link sends it, by the test.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::intents::fixed_clock;
use common::secrets::api_error;
use common::sign_ins::{held, now, sign_ins_overview, FakeSignIns, SignInCall, SignInReply};
use common::ui::{dark_native, open_shell_options, painted_at, token_background};
use gpui_kit::base::{test_support, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Background, ElementId, Entity, Role, TestAppContext, WindowHandle,
};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::secrets_vm::OPEN_SECRETS_LABEL;
use smithagents_app::secrets_vm::{CHECKING_LABEL, CHECK_NOW_LABEL};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::{ChromeEvent, ShellServices, ShellState};
use smithagents_app::sign_ins_vm::{
    probing_text, sign_out_vm, where_line, SignOutVm, Where, ASSIGN_GOES_ON_TEXT, CHECK_ALL_LABEL,
    COPY_LABEL, SIGN_INS_NOT_SAID_TEXT, SIGN_IN_CHECK_GOES_ON_TEXT, SIGN_IN_LABEL, SIGN_OUT_LABEL,
    TRY_AGAIN_LABEL,
};
use smithagents_app::view_models::{SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::settings::{
    interval_item_id, section_header_id, section_id, AGENTS_CAPTION, AGENTS_GROUP_ID,
    CHECK_EVERY_LABEL, INTERVAL_NOTE, NO_PLUGIN_SIGN_INS_ID, NO_PLUGIN_SIGN_INS_TEXT,
    OTHERS_CAPTION, OTHERS_GROUP_ID, SIGN_INS_CHECK_ALL_ID, SIGN_INS_CHECK_ERROR_ID,
    SIGN_INS_CHECK_EVERY_ID, SIGN_INS_INTERVAL_ID, SIGN_INS_INTERVAL_NOTE_ID, SIGN_INS_INTRO,
    SIGN_INS_INTRO_ID, SIGN_INS_RUNTIME_ID, SIGN_INS_UNKNOWN_ID,
};
use smithagents_app::views::sign_ins::{
    held_line_id, held_mark_id, sign_in_account_id, sign_in_assignment_id, sign_in_check_id,
    sign_in_copy_id, sign_in_last_turn_id, sign_in_mark_id, sign_in_message_id, sign_in_open_id,
    sign_in_open_secrets_id, sign_in_probing_id, sign_in_row_error_id, sign_in_row_id,
    sign_in_state_id, sign_in_steps_id, sign_in_time_id, sign_out_cancel_id, sign_out_confirm_id,
    sign_out_open_id, sign_out_question_id, sign_out_steps_id, try_again_id, SignInPlace,
};
use smithagents_app::workspaces::{Place, Runtime, SshRuntime, Workspace, WorkspaceId};
use smithagents_client::remote::Destination;
use smithagents_core::agent::AgentProgram;
use smithagents_core::program::ProgramsStatus;
use smithagents_core::sign_ins::{
    HowToSignIn, LastTurn, SignInHoldReason, SignInState, SignInsOverview, TurnFound,
};

/// How long a command may go unanswered in these tests.
const TIMEOUT: Duration = Duration::from_millis(200);
/// Tall enough for every section, so each row of Sign-ins is painted.
const TALL: f32 = 2600.;

const CLAUDE: &str = "agents:claude_code";
const VAULT: &str = "provider:fake-vault";
const GITHUB: &str = "plugin:github";

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    services: ShellServices,
    fake: Rc<FakeSignIns>,
    home: Rc<tempfile::TempDir>,
}

/// Opens the shell with Settings in the right dock, its model holding
/// `overview` (or none), connected or not, at 2026-12-07 10:00 UTC; its
/// sign-in commands go to a [`FakeSignIns`].
fn open_with(
    cx: &mut TestAppContext,
    overview: Option<SignInsOverview>,
    connected: bool,
) -> Opened {
    let home = Rc::new(tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}")));
    let fake = Rc::new(FakeSignIns::default());
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![],
        latest_seq: 1,
    });
    if connected {
        model.apply(Action::ConnectionChanged(Connection::Connected));
    }
    if let Some(overview) = overview {
        model.apply(Action::SignInsLoaded(overview));
    }
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            sign_in_commands: Some(fake.clone()),
            app_state: Some(AppStateStore::new(home.path())),
            command_timeout: Some(TIMEOUT),
            clock: Some(fixed_clock("2026-12-07T10:00:00Z")),
            ..Default::default()
        },
        (1200., TALL),
    );
    let state = shell.read_with(cx, |shell: &Shell, _| shell.state().clone());
    let services = shell.read_with(cx, |shell: &Shell, _| shell.services().clone());
    frame(cx, window);
    Opened {
        window,
        state,
        services,
        fake,
        home,
    }
}

fn open(cx: &mut TestAppContext) -> Opened {
    open_with(cx, Some(sign_ins_overview()), true)
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("no frame: {e}"));
}

fn with_window<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    let mut out = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        out = Some(f(window, cx));
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    match out {
        Some(out) => out,
        None => panic!("the window did not run"),
    }
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

fn label_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.value().or(element.label()).map(str::to_owned))
    })
}

fn is_shown(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

fn disabled(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.find(id).disabled() == Some(true)
    })
}

/// The color painted at the middle of `id` in the last frame.
fn painted_middle(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Background {
    let id = id.into();
    with_window(cx, window, |window, _| {
        let at = window.find(id).bounds().center();
        painted_at(window, at)
    })
}

fn y_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> f32 {
    let id = id.into();
    with_window(cx, window, |window, _| {
        f32::from(window.find(id).bounds().origin.y)
    })
}

/// The texts painted in the last frame inside the element `id`.
fn texts_within(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Vec<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&id))
            .map(|text| text.text().to_owned())
            .collect()
    })
}

fn calls(opened: &Opened) -> Vec<SignInCall> {
    opened.fake.calls.borrow().clone()
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn place() -> SignInPlace {
    SignInPlace::Settings
}

fn state_word(cx: &mut TestAppContext, opened: &Opened, id: &str) -> Option<String> {
    label_of(cx, opened.window, sign_in_state_id(place(), id))
}

/// `overview` with the row `id` checking.
fn checking(mut overview: SignInsOverview, id: &str) -> SignInsOverview {
    for row in overview.sign_ins.iter_mut().filter(|row| row.id == id) {
        row.checking = true;
    }
    overview
}

#[gpui_kit::test]
fn the_section_sits_before_secrets_and_shows_each_row(cx: &mut TestAppContext) {
    assert_eq!(
        SettingsSection::ALL,
        [
            SettingsSection::Appearance,
            SettingsSection::AgentDefaults,
            SettingsSection::SignIns,
            SettingsSection::Secrets,
            SettingsSection::Repositories,
            SettingsSection::Limits,
        ]
    );
    let opened = open(cx);
    let window = opened.window;
    // Its place in the pane, and its header.
    with_window(cx, window, |window, _| {
        let y = |section| window.find(section_id(section)).bounds().origin.y;
        assert!(y(SettingsSection::AgentDefaults) < y(SettingsSection::SignIns));
        assert!(y(SettingsSection::SignIns) < y(SettingsSection::Secrets));
        let section = window.find(section_id(SettingsSection::SignIns));
        assert_eq!(section.role(), Some(Role::Group));
        assert_eq!(section.label(), Some("Sign-ins"));
        let header = window.find(section_header_id(SettingsSection::SignIns));
        assert_eq!(header.label(), Some("Sign-ins"));
        assert_eq!(header.expanded(), Some(true));
    });
    // The lines above the rows, in order.
    assert_eq!(
        label_of(cx, window, SIGN_INS_RUNTIME_ID).as_deref(),
        Some("Runtime: This computer")
    );
    assert_eq!(
        label_of(cx, window, SIGN_INS_INTRO_ID).as_deref(),
        Some(SIGN_INS_INTRO)
    );
    assert_eq!(
        label_of(cx, window, SIGN_INS_INTERVAL_ID).as_deref(),
        Some("15 minutes")
    );
    assert_eq!(
        label_of(cx, window, SIGN_INS_INTERVAL_NOTE_ID).as_deref(),
        Some(INTERVAL_NOTE)
    );
    assert_eq!(
        label_of(cx, window, SIGN_INS_CHECK_ALL_ID).as_deref(),
        Some(CHECK_ALL_LABEL)
    );
    let section_texts = texts_within(cx, window, section_id(SettingsSection::SignIns));
    assert!(
        section_texts.iter().any(|text| text == CHECK_EVERY_LABEL),
        "{section_texts:?}"
    );
    assert_eq!(
        label_of(cx, window, SIGN_INS_CHECK_EVERY_ID).as_deref(),
        Some(CHECK_EVERY_LABEL)
    );
    let ys = [
        y_of(cx, window, SIGN_INS_RUNTIME_ID),
        y_of(cx, window, SIGN_INS_INTRO_ID),
        y_of(cx, window, SIGN_INS_CHECK_EVERY_ID),
        y_of(cx, window, SIGN_INS_INTERVAL_ID),
        y_of(cx, window, SIGN_INS_INTERVAL_NOTE_ID),
        y_of(cx, window, SIGN_INS_CHECK_ALL_ID),
        y_of(cx, window, AGENTS_GROUP_ID),
        y_of(cx, window, OTHERS_GROUP_ID),
    ];
    assert!(ys.windows(2).all(|pair| pair[0] < pair[1]), "{ys:?}");
    // The two groups, and the rows in each.
    with_window(cx, window, |window, _| {
        let agents = window.find(AGENTS_GROUP_ID);
        assert_eq!(agents.role(), Some(Role::Group));
        assert_eq!(agents.label(), Some(AGENTS_CAPTION));
        let others = window.find(OTHERS_GROUP_ID);
        assert_eq!(others.role(), Some(Role::Group));
        assert_eq!(others.label(), Some(OTHERS_CAPTION));
        let inside = |group: &'static str, id: &str| {
            window
                .find(sign_in_row_id(place(), id))
                .path()
                .starts_with(window.find(group).path())
        };
        assert!(inside(AGENTS_GROUP_ID, CLAUDE));
        assert!(inside(OTHERS_GROUP_ID, VAULT));
        assert!(inside(OTHERS_GROUP_ID, GITHUB));
        let row = |id: &str| window.find(sign_in_row_id(place(), id));
        assert_eq!(row(CLAUDE).label(), Some("Claude Code · Max (personal)"));
        assert_eq!(row(VAULT).label(), Some("Fake Vault"));
        assert_eq!(row(GITHUB).label(), Some("GitHub"));
        assert!(row(VAULT).bounds().origin.y < row(GITHUB).bounds().origin.y);
    });
    assert!(!is_shown(cx, window, NO_PLUGIN_SIGN_INS_ID));
    // Nothing is held, nothing was asked.
    assert!(!is_shown(
        cx,
        window,
        held_line_id(place(), AgentProgram::ClaudeCode)
    ));
    assert!(calls(&opened).is_empty(), "drawing it sends nothing");
}

#[gpui_kit::test]
fn each_row_says_its_state_when_it_was_checked_and_what_it_is_assigned(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    let native = dark_native();
    // Claude Code's row.
    assert_eq!(
        state_word(cx, &opened, CLAUDE).as_deref(),
        Some("Signed in")
    );
    assert_eq!(
        painted_middle(cx, window, sign_in_mark_id(place(), CLAUDE)),
        token_background(&native, "status-ok")
    );
    assert_eq!(
        label_of(cx, window, sign_in_time_id(place(), CLAUDE)).as_deref(),
        Some("checked 4 min ago")
    );
    assert_eq!(
        label_of(cx, window, sign_in_account_id(place(), CLAUDE)).as_deref(),
        Some("Account: owner@example.com · Example Org · max")
    );
    assert_eq!(
        label_of(cx, window, sign_in_assignment_id(place(), CLAUDE)).as_deref(),
        Some("Assigned: this runtime's own Claude Code folder")
    );
    assert_eq!(
        label_of(cx, window, sign_in_last_turn_id(place(), CLAUDE)).as_deref(),
        Some("The last turn, Dec 7 at 9:50 AM, used the assigned sign-in.")
    );
    assert_eq!(
        label_of(cx, window, sign_in_check_id(place(), CLAUDE)).as_deref(),
        Some(CHECK_NOW_LABEL)
    );
    // GitHub's: signed out, in the warning's tone, with its message.
    assert_eq!(
        state_word(cx, &opened, GITHUB).as_deref(),
        Some("Signed out")
    );
    assert_eq!(
        painted_middle(cx, window, sign_in_mark_id(place(), GITHUB)),
        token_background(&native, "status-warn")
    );
    assert_eq!(
        label_of(cx, window, sign_in_message_id(place(), GITHUB)).as_deref(),
        Some("GitHub CLI is not signed in.")
    );
    assert_eq!(
        label_of(cx, window, sign_in_check_id(place(), GITHUB)).as_deref(),
        Some(CHECK_NOW_LABEL)
    );
    // A plugin row has none of an agents row's lines.
    assert!(!is_shown(
        cx,
        window,
        sign_in_assignment_id(place(), GITHUB)
    ));
}

#[gpui_kit::test]
fn a_held_program_has_its_line_above_the_groups(cx: &mut TestAppContext) {
    let mut overview = sign_ins_overview();
    overview.sign_ins[0] = held(overview.sign_ins[0].clone(), SignInHoldReason::SignedOut);
    let opened = open_with(cx, Some(overview), true);
    let window = opened.window;
    let native = dark_native();
    let line = held_line_id(place(), AgentProgram::ClaudeCode);
    assert_eq!(
        label_of(cx, window, line.clone()).as_deref(),
        Some("Claude Code's agents wait until its sign-in is fixed.")
    );
    // Its mark is the warning's, never the colour alone: the words say it.
    assert_eq!(
        painted_middle(cx, window, held_mark_id(place(), AgentProgram::ClaudeCode)),
        token_background(&native, "status-warn")
    );
    assert!(y_of(cx, window, line) < y_of(cx, window, AGENTS_GROUP_ID));
    // Only a held program has a line.
    assert!(!is_shown(
        cx,
        window,
        held_line_id(place(), AgentProgram::Codex)
    ));
}

#[gpui_kit::test]
fn only_agents_rows_say_no_plugin_needs_a_sign_in(cx: &mut TestAppContext) {
    let mut overview = sign_ins_overview();
    overview.sign_ins.truncate(1);
    let opened = open_with(cx, Some(overview), true);
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, NO_PLUGIN_SIGN_INS_ID).as_deref(),
        Some(NO_PLUGIN_SIGN_INS_TEXT)
    );
    assert!(is_shown(cx, window, AGENTS_GROUP_ID));
    assert!(!is_shown(cx, window, OTHERS_GROUP_ID));
}

#[gpui_kit::test]
fn the_sections_name_is_remembered_as_sign_ins(cx: &mut TestAppContext) {
    let opened = open(cx);
    click(
        cx,
        opened.window,
        section_header_id(SettingsSection::SignIns),
    );
    assert!(
        !is_shown(cx, opened.window, SIGN_INS_CHECK_ALL_ID),
        "collapsed"
    );
    let json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(opened.home.path().join("app-state.json"))
            .unwrap_or_else(|e| panic!("no app-state.json: {e}")),
    )
    .unwrap_or_else(|e| panic!("app-state.json is not JSON: {e}"));
    assert_eq!(
        json["collapsed_settings_sections"],
        serde_json::json!(["sign_ins"])
    );
}

#[gpui_kit::test]
fn check_now_and_check_all_ask_the_daemon_and_nothing_is_optimistic(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    let github = sign_in_check_id(place(), GITHUB);

    // A check in flight: the button reads Checking… and waits; the row's
    // state word is unchanged until the overview says so.
    click(cx, window, github.clone());
    assert_eq!(calls(&opened), [SignInCall::Check(Some(GITHUB.into()))]);
    assert_eq!(
        label_of(cx, window, github.clone()).as_deref(),
        Some(CHECKING_LABEL)
    );
    assert!(disabled(cx, window, github.clone()));
    assert_eq!(
        state_word(cx, &opened, GITHUB).as_deref(),
        Some("Signed out")
    );
    click(cx, window, github.clone());
    assert_eq!(calls(&opened).len(), 1, "a second press waits");
    // Another row's button is its own.
    assert!(!disabled(cx, window, sign_in_check_id(place(), VAULT)));
    // The daemon's overview, with the row checking, then the answer.
    dispatch(
        cx,
        &opened,
        Action::SignInsLoaded(checking(sign_ins_overview(), GITHUB)),
    );
    assert_eq!(
        state_word(cx, &opened, GITHUB).as_deref(),
        Some("Checking…")
    );
    opened.fake.answer(SignInReply::Done);
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, github.clone()).as_deref(),
        Some(CHECK_NOW_LABEL)
    );
    assert!(!disabled(cx, window, github.clone()));
    assert!(!is_shown(cx, window, sign_in_row_error_id(place(), GITHUB)));
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));

    // Check all asks for every row.
    click(cx, window, SIGN_INS_CHECK_ALL_ID);
    assert_eq!(calls(&opened).len(), 2);
    assert_eq!(calls(&opened)[1], SignInCall::Check(None));
    assert_eq!(
        label_of(cx, window, SIGN_INS_CHECK_ALL_ID).as_deref(),
        Some(CHECKING_LABEL)
    );
    assert!(disabled(cx, window, SIGN_INS_CHECK_ALL_ID));
    opened.fake.answer(SignInReply::Done);
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, SIGN_INS_CHECK_ALL_ID).as_deref(),
        Some(CHECK_ALL_LABEL)
    );

    // A refusal shows the daemon's sentence under the row and under Check all.
    let refusal = || {
        SignInReply::Failed(api_error(
            409,
            "some_code",
            "The daemon cannot check that now.",
        ))
    };
    opened.fake.queue(refusal());
    click(cx, window, github.clone());
    assert_eq!(
        label_of(cx, window, sign_in_row_error_id(place(), GITHUB)).as_deref(),
        Some("The daemon cannot check that now.")
    );
    assert!(!disabled(cx, window, github.clone()));
    opened.fake.queue(refusal());
    click(cx, window, SIGN_INS_CHECK_ALL_ID);
    assert_eq!(
        label_of(cx, window, SIGN_INS_CHECK_ERROR_ID).as_deref(),
        Some("The daemon cannot check that now.")
    );
    // A new check clears the line of its own.
    click(cx, window, github.clone());
    assert!(!is_shown(cx, window, sign_in_row_error_id(place(), GITHUB)));
    opened.fake.answer(SignInReply::Done);
    frame(cx, window);

    // No answer within the command timeout: the daemon goes on.
    click(cx, window, github.clone());
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, sign_in_row_error_id(place(), GITHUB)).as_deref(),
        Some(SIGN_IN_CHECK_GOES_ON_TEXT)
    );
    assert_eq!(
        label_of(cx, window, github.clone()).as_deref(),
        Some(CHECK_NOW_LABEL)
    );
    assert!(!disabled(cx, window, github));
    with_window(cx, window, |window, _| {
        assert_eq!(
            window.find(sign_in_row_error_id(place(), GITHUB)).role(),
            Some(Role::Status)
        );
    });
}

#[gpui_kit::test]
fn check_every_sets_the_interval(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    click(cx, window, SIGN_INS_INTERVAL_ID);
    let wanted = [
        (Some(5), "5 minutes"),
        (Some(15), "15 minutes"),
        (Some(30), "30 minutes"),
        (Some(60), "1 hour"),
        (Some(240), "4 hours"),
        (Some(1440), "24 hours"),
        (None, "Only when asked"),
    ];
    let entries: Vec<(String, bool)> = with_window(cx, window, |window, _| {
        let menu = window.within("popup-menu");
        let items = menu.find_all_by_role(Role::MenuItem);
        assert_eq!(items.len(), 7);
        wanted
            .iter()
            .map(|(mins, label)| {
                let entry = menu.find(interval_item_id(*mins));
                assert_eq!(entry.label(), Some(*label));
                let item = items
                    .iter()
                    .find(|item| entry.path().starts_with(item.path()))
                    .unwrap_or_else(|| panic!("no menu item holds {label}"));
                ((*label).to_owned(), item.checked() == Some(true))
            })
            .collect()
    });
    assert_eq!(
        entries
            .iter()
            .filter(|(_, checked)| *checked)
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>(),
        ["15 minutes"]
    );
    // Choosing sends it; the button waits for the overview to change.
    with_window(cx, window, |window, cx| {
        window
            .within("popup-menu")
            .click(interval_item_id(None), cx)
    });
    frame(cx, window);
    assert_eq!(calls(&opened), [SignInCall::Interval(None)]);
    assert_eq!(
        label_of(cx, window, SIGN_INS_INTERVAL_ID).as_deref(),
        Some("15 minutes")
    );
    opened.fake.answer(SignInReply::Done);
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, SIGN_INS_INTERVAL_ID).as_deref(),
        Some("15 minutes")
    );
    let mut changed = sign_ins_overview();
    changed.interval_mins = None;
    dispatch(cx, &opened, Action::SignInsLoaded(changed));
    assert_eq!(
        label_of(cx, window, SIGN_INS_INTERVAL_ID).as_deref(),
        Some("Only when asked")
    );
    // A refusal says so under Check all, and the button stays as it was.
    opened.fake.queue(SignInReply::Failed(api_error(
        409,
        "some_code",
        "The daemon cannot do that now.",
    )));
    click(cx, window, SIGN_INS_INTERVAL_ID);
    with_window(cx, window, |window, cx| {
        window
            .within("popup-menu")
            .click(interval_item_id(Some(5)), cx)
    });
    frame(cx, window);
    assert_eq!(calls(&opened).len(), 2);
    assert_eq!(
        label_of(cx, window, SIGN_INS_CHECK_ERROR_ID).as_deref(),
        Some("The daemon cannot do that now.")
    );
    assert_eq!(
        label_of(cx, window, SIGN_INS_INTERVAL_ID).as_deref(),
        Some("Only when asked")
    );
}

#[gpui_kit::test]
fn without_an_overview_or_a_connection_the_section_says_so(cx: &mut TestAppContext) {
    // Connected, the daemon has said nothing yet.
    let opened = open_with(cx, None, true);
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, SIGN_INS_UNKNOWN_ID).as_deref(),
        Some(SIGN_INS_NOT_SAID_TEXT)
    );
    for id in [AGENTS_GROUP_ID, OTHERS_GROUP_ID, NO_PLUGIN_SIGN_INS_ID] {
        assert!(!is_shown(cx, window, id), "{id}");
    }
    assert!(!disabled(cx, window, SIGN_INS_CHECK_ALL_ID));
    assert!(!disabled(cx, window, SIGN_INS_INTERVAL_ID));
    assert_eq!(
        label_of(cx, window, SIGN_INS_RUNTIME_ID).as_deref(),
        Some("Runtime: This computer")
    );
    assert!(calls(&opened).is_empty());

    // Not connected: its own line, and nothing to press.
    let offline = open_with(cx, Some(sign_ins_overview()), false);
    let window = offline.window;
    assert_eq!(
        label_of(cx, window, SIGN_INS_UNKNOWN_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    for id in [AGENTS_GROUP_ID, OTHERS_GROUP_ID, NO_PLUGIN_SIGN_INS_ID] {
        assert!(!is_shown(cx, window, id), "{id}");
    }
    assert!(!is_shown(cx, window, sign_in_row_id(place(), CLAUDE)));
    assert!(disabled(cx, window, SIGN_INS_CHECK_ALL_ID));
    assert!(disabled(cx, window, SIGN_INS_INTERVAL_ID));
    click(cx, window, SIGN_INS_CHECK_ALL_ID);
    assert!(calls(&offline).is_empty());
}

#[gpui_kit::test]
fn the_interval_reads_unavailable_without_an_overview(cx: &mut TestAppContext) {
    let opened = open_with(cx, None, true);
    assert_eq!(
        label_of(cx, opened.window, SIGN_INS_INTERVAL_ID).as_deref(),
        Some("Unavailable")
    );
    let offline = open_with(cx, None, false);
    assert_eq!(
        label_of(cx, offline.window, SIGN_INS_INTERVAL_ID).as_deref(),
        Some("Unavailable")
    );
}

fn toggle(cx: &mut TestAppContext, opened: &Opened) {
    click(
        cx,
        opened.window,
        section_header_id(SettingsSection::SignIns),
    );
}

fn reveal(cx: &mut TestAppContext, opened: &Opened, entry: RailEntry) {
    opened.state.update(cx, |state, cx| state.reveal(entry, cx));
    frame(cx, opened.window);
}

fn refreshes(opened: &Opened) -> usize {
    calls(opened)
        .iter()
        .filter(|call| **call == SignInCall::Refresh)
        .count()
}

#[gpui_kit::test]
fn the_section_asks_for_the_overview_when_it_comes_into_view(cx: &mut TestAppContext) {
    // In view from the start: the connect read it, and nothing that changes
    // after asks either.
    let opened = open(cx);
    assert!(calls(&opened).is_empty());
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));
    assert!(calls(&opened).is_empty());

    // Collapsed: nothing. Expanded again: one read, whose failure shows nowhere.
    toggle(cx, &opened);
    assert!(calls(&opened).is_empty(), "collapsing asks nothing");
    toggle(cx, &opened);
    assert_eq!(calls(&opened), [SignInCall::Refresh]);
    assert!(!disabled(cx, opened.window, SIGN_INS_CHECK_ALL_ID));
    opened.fake.answer(SignInReply::Failed(api_error(
        409,
        "some_code",
        "The daemon cannot read that now.",
    )));
    frame(cx, opened.window);
    assert!(!is_shown(cx, opened.window, SIGN_INS_CHECK_ERROR_ID));
    assert!(!is_shown(cx, opened.window, SIGN_INS_UNKNOWN_ID));
    for id in [CLAUDE, VAULT, GITHUB] {
        assert!(
            !is_shown(cx, opened.window, sign_in_row_error_id(place(), id)),
            "{id}"
        );
    }

    // Settings hidden, then shown again: a second.
    reveal(cx, &opened, RailEntry::Intents);
    assert_eq!(refreshes(&opened), 1, "leaving asks nothing");
    reveal(cx, &opened, RailEntry::Settings);
    assert_eq!(refreshes(&opened), 2);
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));
    assert_eq!(refreshes(&opened), 2);

    // With no overview it asks as well, and not connected it asks nothing.
    let unknown = open_with(cx, None, true);
    assert!(calls(&unknown).is_empty());
    toggle(cx, &unknown);
    toggle(cx, &unknown);
    assert_eq!(refreshes(&unknown), 1);
    let offline = open_with(cx, Some(sign_ins_overview()), false);
    toggle(cx, &offline);
    toggle(cx, &offline);
    reveal(cx, &offline, RailEntry::Intents);
    reveal(cx, &offline, RailEntry::Settings);
    assert!(calls(&offline).is_empty());
    dispatch(
        cx,
        &offline,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert!(calls(&offline).is_empty());
}

#[gpui_kit::test]
fn a_check_alls_ends_say_what_happened_and_the_goes_on_line_goes_with_the_rows(
    cx: &mut TestAppContext,
) {
    let opened = open(cx);
    let window = opened.window;

    // No answer within the command timeout: the daemon goes on; the line
    // stays until the rows change, then goes.
    click(cx, window, SIGN_INS_CHECK_ALL_ID);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, SIGN_INS_CHECK_ERROR_ID).as_deref(),
        Some(ASSIGN_GOES_ON_TEXT)
    );
    assert!(!disabled(cx, window, SIGN_INS_CHECK_ALL_ID));
    let mut changed = sign_ins_overview();
    changed.sign_ins[2].checked_at = None;
    dispatch(cx, &opened, Action::SignInsLoaded(changed));
    assert!(
        !is_shown(cx, window, SIGN_INS_CHECK_ERROR_ID),
        "the rows changed: the goes-on line goes"
    );

    // A refusal stays until the next command, whatever the rows do.
    opened.fake.queue(SignInReply::Failed(api_error(
        409,
        "some_code",
        "The daemon cannot check that now.",
    )));
    click(cx, window, SIGN_INS_CHECK_ALL_ID);
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));
    assert_eq!(
        label_of(cx, window, SIGN_INS_CHECK_ERROR_ID).as_deref(),
        Some("The daemon cannot check that now.")
    );

    // The link lost while it waits: the daemon's silence.
    click(cx, window, SIGN_INS_CHECK_ALL_ID);
    assert!(!is_shown(cx, window, SIGN_INS_CHECK_ERROR_ID));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        label_of(cx, window, SIGN_INS_CHECK_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
}

#[gpui_kit::test]
fn an_interval_change_nobody_answers_says_the_daemon_is_silent(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    click(cx, window, SIGN_INS_INTERVAL_ID);
    with_window(cx, window, |window, cx| {
        window
            .within("popup-menu")
            .click(interval_item_id(Some(5)), cx)
    });
    frame(cx, window);
    assert_eq!(calls(&opened), [SignInCall::Interval(Some(5))]);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, SIGN_INS_CHECK_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    // Nothing is claimed: the button stays as the overview has it.
    assert_eq!(
        label_of(cx, window, SIGN_INS_INTERVAL_ID).as_deref(),
        Some("15 minutes")
    );
    assert!(!disabled(cx, window, SIGN_INS_INTERVAL_ID));
}

#[gpui_kit::test]
fn a_rows_goes_on_line_goes_when_the_overview_changes(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    click(cx, window, sign_in_check_id(place(), GITHUB));
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, sign_in_row_error_id(place(), GITHUB)).as_deref(),
        Some(SIGN_IN_CHECK_GOES_ON_TEXT)
    );
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));
    assert!(
        is_shown(cx, window, sign_in_row_error_id(place(), GITHUB)),
        "an overview that did not change says nothing new"
    );
    let mut changed = sign_ins_overview();
    changed.sign_ins[2].state = smithagents_core::sign_ins::SignInState::SignedIn;
    dispatch(cx, &opened, Action::SignInsLoaded(changed));
    assert!(!is_shown(cx, window, sign_in_row_error_id(place(), GITHUB)));

    // A refusal on a row stays through a change of the overview.
    opened.fake.queue(SignInReply::Failed(api_error(
        409,
        "some_code",
        "The daemon cannot check that now.",
    )));
    click(cx, window, sign_in_check_id(place(), GITHUB));
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));
    assert_eq!(
        label_of(cx, window, sign_in_row_error_id(place(), GITHUB)).as_deref(),
        Some("The daemon cannot check that now.")
    );
}

// ---- Sign in, Sign out and Try again ------------------------------------

fn focused(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).and_then(|element| element.focused()) == Some(true)
    })
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// The shown runtime of the shell is a machine reached over SSH, on `port`.
fn show_ssh_runtime(cx: &mut TestAppContext, opened: &Opened, port: u16) {
    let destination = Destination::parse("dev@build.example")
        .unwrap_or_else(|e| panic!("not a destination: {e}"));
    let mut ssh = SshRuntime::new(destination);
    ssh.port = Some(port);
    let id = WorkspaceId::random();
    let runtime = Runtime::first_of(&id, Place::Ssh(ssh));
    let workspace = Workspace::new(id, "Studio".into(), runtime.clone());
    opened.services.meta.update(cx, |meta, cx| {
        meta.set_workspace(workspace, &runtime.id, cx)
    });
    frame(cx, opened.window);
}

#[gpui_kit::test]
fn sign_in_opens_its_steps_under_the_row(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    // Only a row that is not signed in has Sign in.
    assert!(!is_shown(cx, window, sign_in_open_id(place(), CLAUDE)));
    assert!(!is_shown(cx, window, sign_in_open_id(place(), VAULT)));
    let open_id = sign_in_open_id(place(), GITHUB);
    assert_eq!(
        label_of(cx, window, open_id.clone()).as_deref(),
        Some(SIGN_IN_LABEL)
    );
    assert!(!is_shown(cx, window, sign_in_steps_id(place(), GITHUB)));

    click(cx, window, open_id.clone());
    let steps = sign_in_steps_id(place(), GITHUB);
    let texts = texts_within(cx, window, steps.clone());
    assert_eq!(
        texts,
        [
            "In a terminal on this computer, run:",
            "gh auth login",
            "Then Check now."
        ],
        "{texts:?}"
    );
    // Under its row, and the command in the monospace face.
    assert!(
        y_of(cx, window, steps.clone()) > y_of(cx, window, sign_in_check_id(place(), GITHUB)),
        "under the row's buttons"
    );
    with_window(cx, window, |window, _| {
        assert!(window
            .find(steps.clone())
            .path()
            .starts_with(window.find(sign_in_row_id(place(), GITHUB)).path()));
        assert_eq!(
            window.find(sign_in_copy_id(place(), GITHUB)).label(),
            Some(COPY_LABEL)
        );
    });
    // A second click on its button closes it.
    click(cx, window, open_id.clone());
    assert!(!is_shown(cx, window, steps.clone()));

    // A runtime on another machine: the where line says how to reach it.
    show_ssh_runtime(cx, &opened, 2222);
    click(cx, window, open_id);
    assert_eq!(
        texts_within(cx, window, steps)[0],
        "In a terminal, run ssh -p 2222 dev@build.example, then:"
    );
}

#[gpui_kit::test]
fn a_secrets_sign_in_points_to_settings_secrets(cx: &mut TestAppContext) {
    let mut overview = sign_ins_overview();
    overview.sign_ins[2].sign_in = Some(HowToSignIn::Secrets { help: None });
    let opened = open_with(cx, Some(overview), true);
    let window = opened.window;
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = seen.clone();
    cx.update(|cx| {
        cx.subscribe(&opened.services.chrome, move |_, event: &ChromeEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    click(cx, window, sign_in_open_id(place(), GITHUB));
    let texts = texts_within(cx, window, sign_in_steps_id(place(), GITHUB));
    assert_eq!(
        texts,
        ["Set where it points in Settings, Secrets."],
        "{texts:?}"
    );
    assert_eq!(
        label_of(cx, window, sign_in_open_secrets_id(place(), GITHUB)).as_deref(),
        Some(OPEN_SECRETS_LABEL)
    );
    assert!(!is_shown(cx, window, sign_in_copy_id(place(), GITHUB)));
    click(cx, window, sign_in_open_secrets_id(place(), GITHUB));
    assert!(
        seen.borrow()
            .contains(&ChromeEvent::FocusSettings(SettingsSection::Secrets)),
        "{:?}",
        seen.borrow()
    );
    assert!(calls(&opened).is_empty());
}

// Review Focus 4
#[gpui_kit::test]
fn copy_puts_the_quoted_line_on_the_clipboard(cx: &mut TestAppContext) {
    let mut overview = sign_ins_overview();
    let folder = "/path/to/my home/claude-config";
    let claude = &mut overview.sign_ins[0];
    claude.state = SignInState::SignedOut;
    claude.sign_in = Some(HowToSignIn::Run {
        label: "Claude Code".into(),
        run: vec!["claude".into(), "auth".into(), "login".into()],
        env: [("CLAUDE_CONFIG_DIR".to_owned(), folder.to_owned())].into(),
        help: None,
    });
    if let Some(agents) = claude.agents.as_mut() {
        agents.folder = Some(folder.into());
    }
    let opened = open_with(cx, Some(overview), true);
    let window = opened.window;
    click(cx, window, sign_in_open_id(place(), CLAUDE));
    click(cx, window, sign_in_copy_id(place(), CLAUDE));
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("CLAUDE_CONFIG_DIR='/path/to/my home/claude-config' claude auth login")
    );
    assert!(calls(&opened).is_empty());
}

#[gpui_kit::test]
fn sign_out_asks_under_its_row_when_the_daemon_runs_it(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx);
    let window = opened.window;
    let native = dark_native();
    let open_id = sign_out_open_id(place(), CLAUDE);
    let question = sign_out_question_id(place(), CLAUDE);
    let cancel = sign_out_cancel_id(place(), CLAUDE);
    let confirm = sign_out_confirm_id(place(), CLAUDE);
    assert_eq!(
        label_of(cx, window, open_id.clone()).as_deref(),
        Some(SIGN_OUT_LABEL)
    );
    // The vault has none.
    assert!(!is_shown(cx, window, sign_out_open_id(place(), VAULT)));

    // The question opens under its row, never as a window-wide dialog.
    click(cx, window, open_id.clone());
    let Some(SignOutVm::Confirm { title, text }) =
        sign_out_vm(&sign_ins_overview().sign_ins[0], &Where::ThisComputer)
    else {
        panic!("Claude Code's sign-out is the daemon's");
    };
    assert_eq!(title, "Sign this runtime's Claude Code agents out?");
    let texts = texts_within(cx, window, question.clone());
    assert_eq!(texts, [title.as_str(), text.as_str()], "{texts:?}");
    assert_eq!(
        label_of(cx, window, cancel.clone()).as_deref(),
        Some("Cancel")
    );
    assert_eq!(
        label_of(cx, window, confirm.clone()).as_deref(),
        Some(SIGN_OUT_LABEL)
    );
    with_window(cx, window, |window, _| {
        assert!(window
            .find(question.clone())
            .path()
            .starts_with(window.find(sign_in_row_id(place(), CLAUDE)).path()));
        assert!(window.try_find("dialog").is_none(), "no dialog");
    });
    assert!(
        y_of(cx, window, question.clone()) > y_of(cx, window, open_id.clone()),
        "under the row's buttons"
    );
    // The danger button is the error colour, tinted: the same colour as
    // status-error, at the kit's danger button's opacity.
    let painted = painted_middle(cx, window, confirm.clone())
        .as_solid()
        .unwrap_or_else(|| panic!("Sign out is not painted in one colour"));
    let error = token_background(&native, "status-error")
        .as_solid()
        .unwrap_or_else(|| panic!("status-error is not one colour"));
    assert!(
        (painted.h - error.h).abs() < 1e-4
            && (painted.s - error.s).abs() < 1e-4
            && (painted.l - error.l).abs() < 1e-4
            && painted.a > 0.,
        "Sign out is the danger button: {painted:?} against {error:?}"
    );
    assert_ne!(
        painted_middle(cx, window, cancel.clone()),
        painted_middle(cx, window, confirm.clone()),
        "Cancel is not"
    );
    // Cancel has the focus once it opens.
    assert!(focused(cx, window, cancel.clone()));
    assert!(calls(&opened).is_empty());
}

#[gpui_kit::test]
fn the_question_keeps_the_rules_of_the_apps_questions(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx);
    let window = opened.window;
    let open_id = sign_out_open_id(place(), CLAUDE);
    let question = sign_out_question_id(place(), CLAUDE);
    let cancel = sign_out_cancel_id(place(), CLAUDE);
    let confirm = sign_out_confirm_id(place(), CLAUDE);
    click(cx, window, open_id.clone());
    assert!(focused(cx, window, cancel.clone()));

    // Enter on Cancel cancels: nothing is sent, the button has the focus.
    press(cx, window, "enter");
    assert!(!is_shown(cx, window, question.clone()));
    assert!(calls(&opened).is_empty());
    assert!(focused(cx, window, open_id.clone()));

    // Escape cancels.
    click(cx, window, open_id.clone());
    assert!(focused(cx, window, cancel.clone()));
    press(cx, window, "escape");
    assert!(!is_shown(cx, window, question.clone()));
    assert!(focused(cx, window, open_id.clone()));

    // A click on Cancel cancels.
    click(cx, window, open_id.clone());
    click(cx, window, cancel.clone());
    assert!(!is_shown(cx, window, question.clone()));
    assert!(focused(cx, window, open_id.clone()));

    // A second click on the row's button closes the question too.
    click(cx, window, open_id.clone());
    click(cx, window, open_id.clone());
    assert!(!is_shown(cx, window, question.clone()));

    // With the focus on Sign out, Enter does nothing at all.
    click(cx, window, open_id.clone());
    press(cx, window, "tab");
    assert!(focused(cx, window, confirm.clone()));
    press(cx, window, "enter");
    assert!(is_shown(cx, window, question.clone()), "the question stays");
    assert!(calls(&opened).is_empty(), "Enter sent nothing");
}

#[gpui_kit::test]
fn a_confirmed_sign_out_goes_to_the_daemon_and_a_refusal_shows_under_the_row(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx);
    let window = opened.window;
    let open_id = sign_out_open_id(place(), CLAUDE);
    let question = sign_out_question_id(place(), CLAUDE);
    let confirm = sign_out_confirm_id(place(), CLAUDE);
    click(cx, window, open_id.clone());

    // A click on Sign out sends it and closes the question.
    click(cx, window, confirm.clone());
    assert_eq!(
        calls(&opened),
        [SignInCall::SignOut(AgentProgram::ClaudeCode)]
    );
    assert!(!is_shown(cx, window, question.clone()));
    assert!(focused(cx, window, open_id.clone()));
    assert!(disabled(cx, window, open_id.clone()), "one at a time");
    // A refusal shows its sentence under the row.
    opened.fake.answer(SignInReply::Failed(api_error(
        409,
        "some_code",
        "The daemon cannot sign that out now.",
    )));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, sign_in_row_error_id(place(), CLAUDE)).as_deref(),
        Some("The daemon cannot sign that out now.")
    );
    assert!(!disabled(cx, window, open_id.clone()));
    // Nothing changed until the overview does.
    assert_eq!(
        state_word(cx, &opened, CLAUDE).as_deref(),
        Some("Signed in")
    );
}

#[gpui_kit::test]
fn sign_out_shows_the_command_when_the_daemon_does_not_run_it(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    // A plugin whose sign-out the daemon does not run: the command, shown.
    click(cx, window, sign_out_open_id(place(), GITHUB));
    let Some(SignOutVm::Steps(steps)) =
        sign_out_vm(&sign_ins_overview().sign_ins[2], &Where::ThisComputer)
    else {
        panic!("GitHub's sign-out is shown");
    };
    let mut wanted: Vec<String> = steps.before.clone();
    wanted.extend(steps.command.clone());
    wanted.extend(steps.after.clone());
    assert_eq!(
        label_of(cx, window, sign_in_copy_id(place(), GITHUB)).as_deref(),
        Some(COPY_LABEL)
    );
    assert_eq!(
        texts_within(cx, window, sign_out_steps_id(place(), GITHUB)),
        wanted
    );
    assert_eq!(wanted[0], "To sign GitHub CLI out, run on this computer:");
    assert_eq!(wanted[1], "gh auth logout");
    assert!(calls(&opened).is_empty(), "showing a command sends nothing");
    // Over SSH, the first line is the where line's.
    click(cx, window, sign_out_open_id(place(), GITHUB));
    show_ssh_runtime(cx, &opened, 2222);
    click(cx, window, sign_out_open_id(place(), GITHUB));
    assert_eq!(
        texts_within(cx, window, sign_out_steps_id(place(), GITHUB))[0],
        format!(
            "To sign GitHub CLI out, {}",
            where_line(&Where::Ssh {
                destination: "dev@build.example".into(),
                port: Some(2222)
            })
            .replacen("In", "in", 1)
        )
    );
}

fn probing_status(program_hold_probing: bool) -> ProgramsStatus {
    serde_json::from_value(serde_json::json!({
        "programs": [{
            "program": "claude_code",
            "plugin_id": null,
            "name": "Claude Code",
            "command": "claude",
            "state": "ok",
            "path": null,
            "version": null,
            "minimum": null,
            "installable": false,
            "install_url": null,
            "message": null,
            "checked_at": null,
            "hold": {
                "reason": "refused",
                "since": "2026-12-07T09:55:00Z",
                "until": null,
                "probing": program_hold_probing
            }
        }],
        "git": {
            "state": "ok",
            "path": null,
            "version": null,
            "message": null,
            "checked_at": null
        }
    }))
    .unwrap_or_else(|e| panic!("not the daemon's programs: {e}"))
}

/// `overview` with Claude Code held for `reason`.
fn claude_held(reason: SignInHoldReason) -> SignInsOverview {
    let mut overview = sign_ins_overview();
    overview.sign_ins[0] = held(overview.sign_ins[0].clone(), reason);
    overview
}

#[gpui_kit::test]
fn try_again_is_offered_for_a_refusal_and_says_when_the_program_is_tried(cx: &mut TestAppContext) {
    let opened = open_with(cx, Some(claude_held(SignInHoldReason::Refused)), true);
    let window = opened.window;
    let native = dark_native();
    let again = try_again_id(place(), CLAUDE);
    let probing = sign_in_probing_id(place(), CLAUDE);
    assert_eq!(
        label_of(cx, window, held_line_id(place(), AgentProgram::ClaudeCode)).as_deref(),
        Some("Claude Code's agents wait until its sign-in is fixed.")
    );
    assert_eq!(
        painted_middle(cx, window, held_mark_id(place(), AgentProgram::ClaudeCode)),
        token_background(&native, "status-warn")
    );
    assert_eq!(
        label_of(cx, window, again.clone()).as_deref(),
        Some(TRY_AGAIN_LABEL)
    );
    assert!(!is_shown(cx, window, probing.clone()));

    // The same for a refusal only the program hold set: the row's own
    // sentence names a Try again, which is drawn on the row.
    let mut alone = claude_held(SignInHoldReason::Refused);
    alone.sign_ins[0].message = Some(
        "Claude Code refused its sign-in, so its agents wait. Sign it in again on this runtime, then press Try again in Settings, Agent defaults.".into(),
    );
    dispatch(cx, &opened, Action::SignInsLoaded(alone));
    assert!(is_shown(cx, window, again.clone()));
    assert!(is_shown(cx, window, sign_in_message_id(place(), CLAUDE)));
    dispatch(
        cx,
        &opened,
        Action::SignInsLoaded(claude_held(SignInHoldReason::Refused)),
    );

    // Pressing it asks the daemon and waits for the answer.
    click(cx, window, again.clone());
    assert_eq!(
        calls(&opened),
        [SignInCall::TryAgain(AgentProgram::ClaudeCode)]
    );
    assert!(disabled(cx, window, again.clone()));
    click(cx, window, again.clone());
    assert_eq!(calls(&opened).len(), 1, "a second press waits");
    opened
        .fake
        .answer(SignInReply::Programs(probing_status(true)));
    frame(cx, window);
    assert!(!disabled(cx, window, again.clone()));
    assert_eq!(
        label_of(cx, window, probing.clone()).as_deref(),
        Some(probing_text(AgentProgram::ClaudeCode).as_str())
    );
    assert_eq!(
        probing_text(AgentProgram::ClaudeCode),
        "Claude Code is being tried again with one intent."
    );
    // Rows that read the same hold and the same last turn keep the line,
    // whatever else of the row changed.
    let mut same = claude_held(SignInHoldReason::Refused);
    same.sign_ins[0].checked_at = None;
    dispatch(cx, &opened, Action::SignInsLoaded(same));
    assert!(is_shown(cx, window, probing.clone()), "the same hold stays");
    // A new last turn (a probe that failed) takes it away, and it does not
    // come back with the next overview.
    let mut failed = claude_held(SignInHoldReason::Refused);
    if let Some(agents) = failed.sign_ins[0].agents.as_mut() {
        agents.last_turn = Some(LastTurn {
            at: now(),
            found: TurnFound::Refused,
        });
    }
    dispatch(cx, &opened, Action::SignInsLoaded(failed));
    assert!(!is_shown(cx, window, probing.clone()));
    dispatch(
        cx,
        &opened,
        Action::SignInsLoaded(claude_held(SignInHoldReason::Refused)),
    );
    assert!(!is_shown(cx, window, probing.clone()));

    // An answer whose hold is not probing says nothing; one that is, then
    // an overview without the hold, takes it away.
    click(cx, window, again.clone());
    opened
        .fake
        .answer(SignInReply::Programs(probing_status(false)));
    frame(cx, window);
    assert!(!is_shown(cx, window, probing.clone()));
    click(cx, window, again.clone());
    opened
        .fake
        .answer(SignInReply::Programs(probing_status(true)));
    frame(cx, window);
    assert!(is_shown(cx, window, probing.clone()));
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));
    assert!(!is_shown(cx, window, probing.clone()));
    assert!(!is_shown(cx, window, again.clone()), "no hold, no button");
}

#[gpui_kit::test]
fn a_refused_try_again_says_so_under_the_row(cx: &mut TestAppContext) {
    let opened = open_with(cx, Some(claude_held(SignInHoldReason::Refused)), true);
    let window = opened.window;
    let again = try_again_id(place(), CLAUDE);
    let probing = sign_in_probing_id(place(), CLAUDE);
    opened.fake.queue(SignInReply::Failed(api_error(
        409,
        "some_code",
        "The daemon cannot try that now.",
    )));
    click(cx, window, again.clone());
    assert_eq!(
        label_of(cx, window, sign_in_row_error_id(place(), CLAUDE)).as_deref(),
        Some("The daemon cannot try that now.")
    );
    assert!(!is_shown(cx, window, probing));
}

#[gpui_kit::test]
fn try_again_is_offered_only_for_the_reasons_it_can_lift(cx: &mut TestAppContext) {
    for (reason, line, button) in [
        (SignInHoldReason::AccountOnHold, true, true),
        (SignInHoldReason::Organization, true, true),
        (SignInHoldReason::SignedOut, true, false),
        (SignInHoldReason::OtherSignIn, true, false),
        (SignInHoldReason::Gone, true, false),
        (SignInHoldReason::Limit, false, false),
    ] {
        let opened = open_with(cx, Some(claude_held(reason)), true);
        let window = opened.window;
        assert_eq!(
            is_shown(cx, window, held_line_id(place(), AgentProgram::ClaudeCode)),
            line,
            "{reason:?}"
        );
        assert_eq!(
            is_shown(cx, window, try_again_id(place(), CLAUDE)),
            button,
            "{reason:?}"
        );
    }
}

/// `overview` with Claude Code signed out and offering no Sign out.
fn claude_signed_out(mut overview: SignInsOverview) -> SignInsOverview {
    overview.sign_ins[0].state = SignInState::SignedOut;
    overview.sign_ins[0].sign_out = None;
    overview
}

#[gpui_kit::test]
fn a_question_the_row_no_longer_offers_is_forgotten(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx);
    let window = opened.window;
    let open_id = sign_out_open_id(place(), CLAUDE);
    let question = sign_out_question_id(place(), CLAUDE);
    click(cx, window, open_id.clone());
    assert!(is_shown(cx, window, question.clone()));

    // The row is signed out: its question is gone, and forgotten, so the
    // popover's Escape is not swallowed by a question nobody sees.
    dispatch(
        cx,
        &opened,
        Action::SignInsLoaded(claude_signed_out(sign_ins_overview())),
    );
    assert!(!is_shown(cx, window, question.clone()));
    assert!(!is_shown(cx, window, open_id.clone()));
    // Signed in again, the question does not come back by itself.
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));
    assert!(!is_shown(cx, window, question.clone()));
    assert!(is_shown(cx, window, open_id.clone()));
    // A row that went away and came back is the same.
    click(cx, window, open_id.clone());
    assert!(is_shown(cx, window, question.clone()));
    let mut without = sign_ins_overview();
    without.sign_ins.remove(0);
    dispatch(cx, &opened, Action::SignInsLoaded(without));
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));
    assert!(!is_shown(cx, window, question));
}

#[gpui_kit::test]
fn a_sign_in_panel_the_row_no_longer_offers_is_forgotten(cx: &mut TestAppContext) {
    let opened = open(cx);
    let window = opened.window;
    let steps = sign_in_steps_id(place(), GITHUB);
    click(cx, window, sign_in_open_id(place(), GITHUB));
    assert!(is_shown(cx, window, steps.clone()));

    // GitHub signed in: no Sign in, no steps; signed out again, the steps
    // stay closed.
    let mut signed_in = sign_ins_overview();
    signed_in.sign_ins[2].state = SignInState::SignedIn;
    dispatch(cx, &opened, Action::SignInsLoaded(signed_in));
    assert!(!is_shown(cx, window, steps.clone()));
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));
    assert!(is_shown(cx, window, sign_in_open_id(place(), GITHUB)));
    assert!(!is_shown(cx, window, steps));
}

#[gpui_kit::test]
fn escape_with_the_focus_on_sign_out_closes_the_question(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx);
    let window = opened.window;
    let open_id = sign_out_open_id(place(), CLAUDE);
    let question = sign_out_question_id(place(), CLAUDE);
    click(cx, window, open_id.clone());
    press(cx, window, "tab");
    assert!(focused(cx, window, sign_out_confirm_id(place(), CLAUDE)));
    press(cx, window, "escape");
    assert!(!is_shown(cx, window, question));
    assert!(focused(cx, window, open_id));
    assert!(calls(&opened).is_empty());
}
