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
use common::sign_ins::{held, sign_ins_overview, FakeSignIns, SignInCall, SignInReply};
use common::ui::{dark_native, open_shell_options, painted_at, token_background};
use gpui_kit::base::{test_support, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Background, ElementId, Entity, Role, TestAppContext, WindowHandle,
};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::secrets_vm::{CHECKING_LABEL, CHECK_NOW_LABEL};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::ShellState;
use smithagents_app::sign_ins_vm::{
    ASSIGN_GOES_ON_TEXT, CHECK_ALL_LABEL, SIGN_INS_NOT_SAID_TEXT, SIGN_IN_CHECK_GOES_ON_TEXT,
};
use smithagents_app::view_models::{SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::settings::{
    interval_item_id, section_header_id, section_id, AGENTS_CAPTION, AGENTS_GROUP_ID,
    CHECK_EVERY_LABEL, INTERVAL_NOTE, NO_PLUGIN_SIGN_INS_ID, NO_PLUGIN_SIGN_INS_TEXT,
    OTHERS_CAPTION, OTHERS_GROUP_ID, SIGN_INS_CHECK_ALL_ID, SIGN_INS_CHECK_ERROR_ID,
    SIGN_INS_INTERVAL_ID, SIGN_INS_INTERVAL_NOTE_ID, SIGN_INS_INTRO, SIGN_INS_INTRO_ID,
    SIGN_INS_RUNTIME_ID, SIGN_INS_UNKNOWN_ID,
};
use smithagents_app::views::sign_ins::{
    held_line_id, held_mark_id, sign_in_account_id, sign_in_assignment_id, sign_in_check_id,
    sign_in_last_turn_id, sign_in_mark_id, sign_in_message_id, sign_in_row_error_id,
    sign_in_row_id, sign_in_state_id, sign_in_time_id, SignInPlace,
};
use smithagents_core::agent::AgentProgram;
use smithagents_core::sign_ins::{SignInHoldReason, SignInsOverview};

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
    frame(cx, window);
    Opened {
        window,
        state,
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
    let ys = [
        y_of(cx, window, SIGN_INS_RUNTIME_ID),
        y_of(cx, window, SIGN_INS_INTRO_ID),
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
