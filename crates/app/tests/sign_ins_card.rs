//! The card's Sign-ins button, the label on the runtime's line, and the
//! popover the button opens. Headless (`#[gpui_kit::test]`): the root over
//! shells whose sign-in commands are a `FakeSignIns` of their own, no daemon,
//! no `ssh`, nothing real. The overview is the sign-in fixtures': Claude Code
//! (labelled "Max (personal)"), a vault that is signed in and GitHub, which
//! is not.

mod common;

use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use common::feedback::{act, capture_now, FeedbackSetup};
use common::intents::{intent, model_with, FakeIntents};
use common::page::{click, drawn, frame, has_focus, name, open_with, press, shell_state};
use common::root::{no_remote, offline_shells_with_sign_ins, BuiltSignIns};
use common::secrets::api_error;
use common::sign_ins::{held, sign_ins_overview, SignInCall, SignInReply};
use common::ui::{dark_native, painted_at, token_background};
use gpui_kit::base::{test_support, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, size, AppContext as _, ElementId, Entity, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, TestAppContext, WindowHandle,
};
use serde_json::{json, Value};
use smithagents_app::app_root::{AppRoot, ShellFactory};
use smithagents_app::feedback::draft::DraftStore;
use smithagents_app::limits_vm::NO_READINGS_TEXT;
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::ShellOptions;
use smithagents_app::sign_ins_vm::{ASSIGN_GOES_ON_TEXT, SIGN_INS_NOT_SAID_TEXT};
use smithagents_app::view_models::{LeftPaneMode, SettingsSection, NOT_CONNECTED_TEXT};
use smithagents_app::views::intents::{intent_card_id, QUEUED_REASON_ID};
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::settings::{section_header_id, section_id};
use smithagents_app::views::sign_ins::{
    assign_open_id, keep_it_id, renew_id, sign_in_row_id, sign_out_cancel_id, sign_out_open_id,
    sign_out_question_id, SignInPlace,
};
use smithagents_app::views::workspaces::{
    CARD_ID, CARD_MARKER_ID, CARD_RUNTIME_ID, CARD_RUNTIME_MARKER_ID, CARD_RUNTIME_MARK_ID,
    CARD_SIGN_INS_ID, RUNTIME_INFO_ID, SIGN_INS_POPOVER_CHECK_ALL_ID, SIGN_INS_POPOVER_ERROR_ID,
    SIGN_INS_POPOVER_ID, SIGN_INS_POPOVER_RUNTIME_ID, SIGN_INS_POPOVER_SETTINGS_ID,
    SIGN_INS_POPOVER_UNKNOWN_ID,
};
use smithagents_core::agent::{Repo, SourceControl};
use smithagents_core::feedback::FeedbackSettings;
use smithagents_core::ids::RepoId;
use smithagents_core::intent::{IntentState, Phase};
use smithagents_core::sign_ins::{SignInChoice, SignInHoldReason, SignInState, SignInsOverview};

const CLAUDE: &str = "agents:claude_code";
const VAULT: &str = "provider:fake-vault";
const GITHUB: &str = "plugin:github";

/// The pointer rests on a line for this long before its popover shows.
const REST: Duration = Duration::from_millis(700);

const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
const BUILD_BOX_RUNTIME: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";

struct Opened {
    window: WindowHandle<Root>,
    root: Entity<AppRoot>,
    sign_ins: BuiltSignIns,
    _home: tempfile::TempDir,
}

/// Studio with "Laptop" on this computer and "build box" on another
/// machine, shown at Laptop: the card has two runtimes.
fn two_runtimes() -> Value {
    json!({"version": 1, "last_opened": STUDIO, "workspaces": [
        {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
        {"id": STUDIO, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [
                {"id": BUILD_BOX_RUNTIME, "kind": "ssh", "name": "build box",
                 "destination": "dev@build.example", "port": null, "home": "~/.smithagents",
                 "data_path": "auto", "https_port": 7443, "https_listen": "0.0.0.0",
                 "https_address": null},
            ]},
    ]})
}

/// The root over `list` (none: the built-in Main on this computer), its
/// shown shell connected and given the fixtures' overview.
fn open(cx: &mut TestAppContext, list: Value) -> Opened {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("no app home: {e}"));
    let (shells, _, sign_ins) = offline_shells_with_sign_ins(home.path(), |_| vec![]);
    open_over(cx, list, home, shells, sign_ins)
}

/// [`open`] over `shells`, whose sign-in commands are `sign_ins`.
fn open_over(
    cx: &mut TestAppContext,
    list: Value,
    home: tempfile::TempDir,
    shells: ShellFactory,
    sign_ins: BuiltSignIns,
) -> Opened {
    let (window, root) = open_with(cx, home.path(), list, no_remote(home.path()), shells, false);
    let opened = Opened {
        window,
        root,
        sign_ins,
        _home: home,
    };
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));
    opened
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    shell_state(cx, &opened.root).update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn wait(cx: &mut TestAppContext, window: WindowHandle<Root>, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
    frame(cx, window);
}

fn hover(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.hover(id, cx)
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    cx.run_until_parked();
}

fn y_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> f32 {
    let id = id.into();
    let mut y = 0.;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        y = f32::from(window.find(id).bounds().origin.y);
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    y
}

/// The texts painted inside the element `id`, top to bottom, on a fresh
/// frame.
fn texts_within(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Vec<String> {
    let id = id.into();
    let mut texts = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        texts = test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&id))
            .map(|text| text.text().to_owned())
            .collect();
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    texts
}

/// Whether the element `inner` is drawn inside the element `outer`.
fn inside(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    inner: impl Into<ElementId>,
    outer: impl Into<ElementId>,
) -> bool {
    let (inner, outer) = (inner.into(), outer.into());
    let mut found = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        found = window
            .find(inner)
            .path()
            .starts_with(window.find(outer).path());
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    found
}

/// Presses Tab until the element `id` has the focus.
fn tab_to(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    for _ in 0..60 {
        if has_focus(cx, window, id.clone()) {
            return;
        }
        press(cx, window, "tab");
    }
    panic!("Tab never reached {id:?}");
}

fn popover_row(id: &str) -> ElementId {
    sign_in_row_id(SignInPlace::Popover, id)
}

fn compact(cx: &mut TestAppContext, opened: &Opened) {
    shell_state(cx, &opened.root).update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    frame(cx, opened.window);
}

#[gpui_kit::test]
fn the_button_reads_the_count_and_opens_the_popover(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Value::Null);
    let window = opened.window;

    // The button, after the runtime's line and outside it.
    assert_eq!(texts_within(cx, window, CARD_SIGN_INS_ID), ["1 signed out"]);
    assert_eq!(name(cx, window, CARD_SIGN_INS_ID), "Sign-ins: 1 signed out");
    assert!(y_of(cx, window, CARD_SIGN_INS_ID) > y_of(cx, window, CARD_RUNTIME_ID));
    assert!(!inside(cx, window, CARD_SIGN_INS_ID, CARD_RUNTIME_ID));
    // The runtime's line carries the default program's label.
    assert_eq!(
        texts_within(cx, window, CARD_RUNTIME_ID),
        ["Runtime: This computer · Max (personal)"]
    );
    // Hovering the button opens no popover; hovering the line opens the
    // runtime's, whose first line has no label.
    hover(cx, window, CARD_SIGN_INS_ID);
    wait(cx, window, REST);
    assert!(!drawn(cx, window, RUNTIME_INFO_ID));
    hover(cx, window, CARD_RUNTIME_ID);
    wait(cx, window, REST);
    assert_eq!(
        texts_within(cx, window, RUNTIME_INFO_ID)
            .first()
            .map(String::as_str),
        Some("Runtime: This computer")
    );

    // A click opens the Sign-ins popover and closes the runtime's.
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
    click(cx, window, CARD_SIGN_INS_ID);
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));
    assert!(!drawn(cx, window, RUNTIME_INFO_ID));
    assert_eq!(name(cx, window, SIGN_INS_POPOVER_ID), "Sign-ins");
    assert_eq!(
        texts_within(cx, window, SIGN_INS_POPOVER_RUNTIME_ID),
        ["Runtime: This computer"]
    );
    // The rows, in order, then Check all and Settings….
    let ys: Vec<f32> = [
        SIGN_INS_POPOVER_RUNTIME_ID.to_owned().into(),
        popover_row(CLAUDE),
        popover_row(VAULT),
        popover_row(GITHUB),
        SIGN_INS_POPOVER_CHECK_ALL_ID.to_owned().into(),
    ]
    .into_iter()
    .map(|id: ElementId| y_of(cx, window, id))
    .collect();
    assert!(ys.windows(2).all(|pair| pair[0] < pair[1]), "{ys:?}");
    assert_eq!(name(cx, window, SIGN_INS_POPOVER_SETTINGS_ID), "Settings…");
    assert_eq!(name(cx, window, SIGN_INS_POPOVER_CHECK_ALL_ID), "Check all");
    assert!(has_focus(cx, window, SIGN_INS_POPOVER_ID));
    assert!(opened.sign_ins.borrow()[0].calls.borrow().is_empty());

    // Escape closes it and the focus returns to the button.
    press(cx, window, "escape");
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
    assert!(has_focus(cx, window, CARD_SIGN_INS_ID));
}

#[gpui_kit::test]
fn the_popover_has_no_assign_button(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Value::Null);
    let window = opened.window;
    click(cx, window, CARD_SIGN_INS_ID);
    // Claude Code's row is drawn, with its Check now, but Assign… and
    // Change… are Settings'.
    assert!(drawn(cx, window, popover_row(CLAUDE)));
    // The test window also draws Settings, which has the button: it is not
    // inside the popover.
    assert!(drawn(cx, window, assign_open_id(CLAUDE)));
    assert!(!inside(
        cx,
        window,
        assign_open_id(CLAUDE),
        SIGN_INS_POPOVER_ID
    ));
}

#[gpui_kit::test]
fn the_popover_has_no_keep_it_and_no_renew(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Value::Null);
    let window = opened.window;
    // Claude Code with the token in Secrets, once not kept and once kept:
    // the rows offer Keep it and Renew… where the forms live, in Settings.
    for (choice, button) in [
        (SignInChoice::Machine, keep_it_id(CLAUDE)),
        (SignInChoice::Secrets, renew_id(CLAUDE)),
    ] {
        let mut overview = sign_ins_overview();
        if let Some(agents) = overview.sign_ins[0].agents.as_mut() {
            agents.choice = choice;
            agents.variables = vec!["CLAUDE_CODE_OAUTH_TOKEN".to_owned()];
            agents.folder = None;
        }
        dispatch(cx, &opened, Action::SignInsLoaded(overview));
        click(cx, window, CARD_SIGN_INS_ID);
        assert!(drawn(cx, window, popover_row(CLAUDE)));
        assert!(drawn(cx, window, button.clone()), "Settings has it");
        assert!(!inside(cx, window, button, SIGN_INS_POPOVER_ID));
        click(cx, window, SIGN_INS_POPOVER_SETTINGS_ID);
        assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
    }
}

#[gpui_kit::test]
fn the_popovers_question_has_its_own_escape(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Value::Null);
    let window = opened.window;
    let place = SignInPlace::Popover;
    let sign_out = sign_out_open_id(place, CLAUDE);
    let question = sign_out_question_id(place, CLAUDE);
    click(cx, window, CARD_SIGN_INS_ID);

    // The question opens under its row and the popover stays; Cancel closes
    // it and leaves the popover open.
    click(cx, window, sign_out.clone());
    assert!(drawn(cx, window, question.clone()));
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));
    assert!(inside(cx, window, question.clone(), SIGN_INS_POPOVER_ID));
    click(cx, window, sign_out_cancel_id(place, CLAUDE));
    assert!(!drawn(cx, window, question.clone()));
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));

    // With the question open, Escape closes the question only, the focus on
    // its row's Sign out; a second Escape closes the popover.
    click(cx, window, sign_out.clone());
    press(cx, window, "escape");
    assert!(!drawn(cx, window, question.clone()));
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));
    assert!(has_focus(cx, window, sign_out.clone()));
    press(cx, window, "escape");
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
    assert!(has_focus(cx, window, CARD_SIGN_INS_ID));

    // The focus anywhere else in the popover: the same.
    click(cx, window, CARD_SIGN_INS_ID);
    click(cx, window, sign_out.clone());
    tab_to(cx, window, SIGN_INS_POPOVER_CHECK_ALL_ID);
    press(cx, window, "escape");
    assert!(!drawn(cx, window, question));
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));
    assert!(has_focus(cx, window, sign_out));
    assert!(opened.sign_ins.borrow()[0].calls.borrow().is_empty());
}

#[gpui_kit::test]
fn settings_closes_the_popover_and_shows_the_section(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Value::Null);
    let window = opened.window;
    click(cx, window, CARD_SIGN_INS_ID);
    click(cx, window, SIGN_INS_POPOVER_SETTINGS_ID);
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
    assert!(drawn(cx, window, section_id(SettingsSection::SignIns)));
    assert!(has_focus(
        cx,
        window,
        section_header_id(SettingsSection::SignIns)
    ));
}

#[gpui_kit::test]
fn check_all_in_the_popover_asks_the_daemon(cx: &mut TestAppContext) {
    let opened = open(cx, Value::Null);
    let window = opened.window;
    click(cx, window, CARD_SIGN_INS_ID);
    click(cx, window, SIGN_INS_POPOVER_CHECK_ALL_ID);
    assert_eq!(
        opened.sign_ins.borrow()[0].calls.borrow().clone(),
        [SignInCall::Check(None)]
    );
}

#[gpui_kit::test]
fn no_connection_or_no_overview_no_button(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Value::Null);
    let window = opened.window;
    assert!(drawn(cx, window, CARD_SIGN_INS_ID));

    // Nothing said yet: no button; a popover that was open says so.
    click(cx, window, CARD_SIGN_INS_ID);
    dispatch(cx, &opened, Action::SignInsUnknown);
    assert!(!drawn(cx, window, CARD_SIGN_INS_ID));
    assert_eq!(
        texts_within(cx, window, SIGN_INS_POPOVER_UNKNOWN_ID),
        [SIGN_INS_NOT_SAID_TEXT]
    );
    // Not connected: its own line, and the runtime's line has no label.
    dispatch(cx, &opened, Action::SignInsLoaded(sign_ins_overview()));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert!(!drawn(cx, window, CARD_SIGN_INS_ID));
    assert_eq!(
        texts_within(cx, window, SIGN_INS_POPOVER_UNKNOWN_ID),
        [NOT_CONNECTED_TEXT]
    );
    assert_eq!(
        texts_within(cx, window, CARD_RUNTIME_ID),
        ["Runtime: This computer"]
    );
    press(cx, window, "escape");
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
}

#[gpui_kit::test]
fn with_two_runtimes_the_button_follows_the_selector(cx: &mut TestAppContext) {
    let opened = open(cx, two_runtimes());
    let window = opened.window;
    assert_eq!(texts_within(cx, window, CARD_SIGN_INS_ID), ["1 signed out"]);
    assert!(y_of(cx, window, CARD_SIGN_INS_ID) > y_of(cx, window, CARD_RUNTIME_ID));
    assert!(!inside(cx, window, CARD_SIGN_INS_ID, CARD_RUNTIME_ID));
    click(cx, window, CARD_SIGN_INS_ID);
    assert_eq!(
        texts_within(cx, window, SIGN_INS_POPOVER_RUNTIME_ID),
        ["Runtime: Laptop"]
    );
}

#[gpui_kit::test]
fn the_compact_card_has_no_button_and_names_the_count(cx: &mut TestAppContext) {
    let opened = open(cx, Value::Null);
    let window = opened.window;
    compact(cx, &opened);
    assert!(!drawn(cx, window, CARD_SIGN_INS_ID));
    assert_eq!(
        name(cx, window, CARD_MARKER_ID),
        "Workspace Main, Runtime: This computer · Max (personal), connected, 1 signed out"
    );

    // Two runtimes: the runtime's marker carries it; the Workspace's has none.
    let two = open(cx, two_runtimes());
    compact(cx, &two);
    assert!(!drawn(cx, two.window, CARD_SIGN_INS_ID));
    assert_eq!(
        name(cx, two.window, CARD_RUNTIME_MARKER_ID),
        "Runtime: Laptop · Max (personal), connected, 1 signed out"
    );
    assert_eq!(
        name(cx, two.window, CARD_MARKER_ID),
        "Workspace Studio, connected"
    );
}

#[gpui_kit::test]
fn the_popover_scrolls_within_the_room_the_card_gives_it(cx: &mut TestAppContext) {
    let opened = open(cx, Value::Null);
    let window = opened.window;
    // A window too short for the three rows, Check all and Settings….
    cx.simulate_window_resize(window.into(), size(px(1000.), px(260.)));
    frame(cx, window);
    click(cx, window, CARD_SIGN_INS_ID);
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));

    let (mut popover_bottom, mut viewport) = (0., 0.);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        popover_bottom = f32::from(window.find(SIGN_INS_POPOVER_ID).bounds().bottom());
        viewport = f32::from(window.viewport_size().height);
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    assert!(
        popover_bottom <= viewport,
        "the popover ends at {popover_bottom}, the window at {viewport}"
    );

    // Scrolled to its end, Settings… is in reach and opens Settings.
    cx.update_window(window.into(), |_, window, cx| {
        window.scroll(
            SIGN_INS_POPOVER_ID,
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-5000.))),
            cx,
        );
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    cx.run_until_parked();
    frame(cx, window);
    let (mut button_bottom, mut viewport) = (0., 0.);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        button_bottom = f32::from(window.find(SIGN_INS_POPOVER_SETTINGS_ID).bounds().bottom());
        viewport = f32::from(window.viewport_size().height);
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    assert!(
        button_bottom <= viewport,
        "Settings… ends at {button_bottom}, the window at {viewport}"
    );
    click(cx, window, SIGN_INS_POPOVER_SETTINGS_ID);
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
    assert!(drawn(cx, window, section_id(SettingsSection::SignIns)));
}

#[gpui_kit::test]
fn a_press_on_the_buttons_blank_row_closes_the_popover(cx: &mut TestAppContext) {
    let opened = open(cx, Value::Null);
    let window = opened.window;
    click(cx, window, CARD_SIGN_INS_ID);
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));

    // Just left of the button, in the padding of the card's row that holds it.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let button = window.find(CARD_SIGN_INS_ID).bounds();
        let at = point(button.origin.x - px(4.), button.origin.y + px(4.));
        let modifiers = Modifiers::default();
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap_or_else(|e| panic!("no window: {e}"));
    cx.run_until_parked();
    frame(cx, window);
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
}

#[gpui_kit::test]
fn the_popovers_check_all_says_a_refusal_and_that_the_daemon_goes_on(cx: &mut TestAppContext) {
    let opened = open(cx, Value::Null);
    let window = opened.window;
    let fake = opened.sign_ins.borrow()[0].clone();
    click(cx, window, CARD_SIGN_INS_ID);
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ERROR_ID));

    // A refusal shows the daemon's sentence under the buttons.
    fake.queue(SignInReply::Failed(api_error(
        409,
        "some_code",
        "The daemon cannot check that now.",
    )));
    click(cx, window, SIGN_INS_POPOVER_CHECK_ALL_ID);
    assert_eq!(
        name(cx, window, SIGN_INS_POPOVER_ERROR_ID),
        "The daemon cannot check that now."
    );

    // No answer within the command timeout: the daemon goes on; the line
    // goes when the rows next change.
    click(cx, window, SIGN_INS_POPOVER_CHECK_ALL_ID);
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ERROR_ID));
    wait(cx, window, Duration::from_secs(61));
    assert_eq!(
        name(cx, window, SIGN_INS_POPOVER_ERROR_ID),
        ASSIGN_GOES_ON_TEXT
    );
    let mut changed = sign_ins_overview();
    changed.interval_mins = Some(30);
    dispatch(cx, &opened, Action::SignInsLoaded(changed));
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ERROR_ID));
}

#[gpui_kit::test]
fn enter_and_space_on_the_button_open_the_popover(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Value::Null);
    let window = opened.window;
    tab_to(cx, window, CARD_SIGN_INS_ID);
    for key in ["enter", "space"] {
        press(cx, window, key);
        assert!(drawn(cx, window, SIGN_INS_POPOVER_ID), "{key} opens it");
        assert!(has_focus(cx, window, SIGN_INS_POPOVER_ID), "{key}");
        press(cx, window, "escape");
        assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
        assert!(has_focus(cx, window, CARD_SIGN_INS_ID));
    }
}

#[gpui_kit::test]
fn a_press_outside_the_popover_closes_it(cx: &mut TestAppContext) {
    let opened = open(cx, Value::Null);
    let window = opened.window;
    click(cx, window, CARD_SIGN_INS_ID);
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));
    // A press inside it does not.
    click(cx, window, SIGN_INS_POPOVER_RUNTIME_ID);
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));
    // The runtime's line is outside it.
    click(cx, window, CARD_RUNTIME_ID);
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
}

#[gpui_kit::test]
fn the_popover_is_not_shown_over_the_cards_menu(cx: &mut TestAppContext) {
    let opened = open(cx, Value::Null);
    let window = opened.window;
    click(cx, window, CARD_SIGN_INS_ID);
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));
    click(cx, window, CARD_ID);
    assert!(drawn(cx, window, "popup-menu"), "the card's menu is open");
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
}

#[gpui_kit::test]
fn the_popover_is_not_shown_over_the_start_page(cx: &mut TestAppContext) {
    let opened = open(cx, Value::Null);
    let window = opened.window;
    click(cx, window, CARD_SIGN_INS_ID);
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));
    press(cx, window, "cmd-shift-o");
    assert!(opened.root.read_with(cx, |root, _| root.page_shown()));
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
    // Back from the page, it stays closed: nothing opened it again.
    press(cx, window, "escape");
    assert!(!opened.root.read_with(cx, |root, _| root.page_shown()));
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
}

#[gpui_kit::test]
fn the_popover_is_not_shown_over_the_annotator(cx: &mut TestAppContext) {
    let setup = Rc::new(FeedbackSetup::new());
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("no app home: {e}"));
    let (shells, sign_ins) = shells_with_feedback(home.path(), &setup);
    let opened = open_over(cx, Value::Null, home, shells, sign_ins);
    let window = opened.window;
    click(cx, window, CARD_SIGN_INS_ID);
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));

    let feedback = opened
        .root
        .read_with(cx, |root, cx| root.shell().read(cx).feedback().clone());
    capture_now(cx, window, &feedback, &setup);
    frame(cx, window);
    let annotating = |cx: &mut TestAppContext| {
        opened
            .root
            .read_with(cx, |root, cx| root.shell().read(cx).annotator().is_some())
    };
    assert!(annotating(cx), "the annotator is open");
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
    act(cx, window, &feedback, |feedback, _, cx| {
        feedback.finish_annotating(cx)
    });
    frame(cx, window);
    assert!(!annotating(cx));
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
}

#[gpui_kit::test]
fn escape_closes_the_popover_when_its_question_was_pruned(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Value::Null);
    let window = opened.window;
    let place = SignInPlace::Popover;
    let question = sign_out_question_id(place, CLAUDE);
    click(cx, window, CARD_SIGN_INS_ID);
    click(cx, window, sign_out_open_id(place, CLAUDE));
    assert!(drawn(cx, window, question.clone()));

    // The daemon says the program is signed out and has no sign-out to offer.
    let mut overview = sign_ins_overview();
    if let Some(row) = overview.sign_ins.first_mut() {
        row.state = SignInState::SignedOut;
        row.sign_out = None;
    }
    dispatch(cx, &opened, Action::SignInsLoaded(overview));
    assert!(!drawn(cx, window, question));
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));

    // No question is open: Escape is not swallowed.
    press(cx, window, "escape");
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
}

/// Offline shells, each with a `FakeSignIns` and the feedback `setup`, whose
/// meta repository is one repository.
fn shells_with_feedback(home: &Path, setup: &Rc<FeedbackSetup>) -> (ShellFactory, BuiltSignIns) {
    let (mut with_sign_ins, _, built) = offline_shells_with_sign_ins(home, |_| vec![]);
    let at: DateTime<Utc> = "2026-11-20T09:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a fixed time: {e}"));
    let repo = Repo {
        id: RepoId::new(),
        path: "/work/alpha".into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: at,
    };
    let setup = setup.clone();
    let factory: ShellFactory = Box::new(move |workspace, runtime, folder| {
        let mut model = model_with(vec![], vec![], vec![repo.clone()]);
        model.apply(Action::FeedbackSettingsLoaded(FeedbackSettings {
            meta_repo_id: Some(repo.id),
        }));
        let mut feedback = setup
            .options()
            .feedback
            .unwrap_or_else(|| panic!("the setup has feedback options"));
        feedback.store = Some(DraftStore::new(folder));
        ShellOptions {
            model,
            feedback: Some(feedback),
            intent_commands: Some(Rc::new(FakeIntents::default())),
            ..with_sign_ins(workspace, runtime, folder)
        }
    });
    (factory, built)
}

#[gpui_kit::test]
fn a_popover_open_when_the_card_turns_compact_goes(cx: &mut TestAppContext) {
    let opened = open(cx, Value::Null);
    let window = opened.window;
    click(cx, window, CARD_SIGN_INS_ID);
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));
    compact(cx, &opened);
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
}

/// The fixtures' overview with Claude Code held for `reason`, or not held.
fn claude_held_overview(reason: Option<SignInHoldReason>) -> SignInsOverview {
    let mut overview = sign_ins_overview();
    if let Some(reason) = reason {
        overview.sign_ins[0] = held(overview.sign_ins[0].clone(), reason);
    }
    overview
}

#[gpui_kit::test]
fn a_held_program_marks_the_runtime_and_its_popover_says_why(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Value::Null);
    let window = opened.window;
    let queued = intent("me", IntentState::Queued, Phase::Review);
    dispatch(cx, &opened, Action::IntentsLoaded(vec![queued.clone()]));

    // Queued, nothing held: no mark, and the popover has nothing to read
    // (the limits are not known).
    assert!(!drawn(cx, window, CARD_RUNTIME_MARK_ID));
    hover(cx, window, CARD_RUNTIME_ID);
    wait(cx, window, REST);
    assert!(texts_within(cx, window, RUNTIME_INFO_ID)
        .iter()
        .any(|text| text == NO_READINGS_TEXT));

    // Claude Code held signed out: the mark, the line's name and the
    // popover's sentence.
    dispatch(
        cx,
        &opened,
        Action::SignInsLoaded(claude_held_overview(Some(SignInHoldReason::SignedOut))),
    );
    assert!(drawn(cx, window, CARD_RUNTIME_MARK_ID));
    // The mark is a dot in status-warn, as a limits hold's is.
    let mark = cx
        .update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let at = window.find(CARD_RUNTIME_MARK_ID).bounds().center();
            painted_at(window, at)
        })
        .unwrap_or_else(|e| panic!("no window: {e}"));
    assert_eq!(mark, token_background(&dark_native(), "status-warn"));
    assert_eq!(
        name(cx, window, CARD_RUNTIME_ID),
        "Runtime: This computer · Max (personal), connected, queue held"
    );
    hover(cx, window, CARD_RUNTIME_ID);
    wait(cx, window, REST);
    let lines = texts_within(cx, window, RUNTIME_INFO_ID);
    assert_eq!(
        lines.first().map(String::as_str),
        Some("Runtime: This computer")
    );
    assert!(
        lines
            .iter()
            .any(|line| line == "Queue held: Claude Code is not signed in"),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line == NO_READINGS_TEXT),
        "{lines:?}"
    );

    // The intent's card says the same, and where to look.
    shell_state(cx, &opened.root).update(cx, |state, cx| {
        state.set_right_entry(RailEntry::Intents, cx)
    });
    frame(cx, window);
    click(cx, window, intent_card_id(queued.id));
    assert_eq!(
        texts_within(cx, window, QUEUED_REASON_ID),
        ["Waiting: Claude Code is not signed in. Sign-ins says how."]
    );

    // The hold goes: the mark and the reason with it.
    dispatch(
        cx,
        &opened,
        Action::SignInsLoaded(claude_held_overview(None)),
    );
    assert!(!drawn(cx, window, CARD_RUNTIME_MARK_ID));
    assert_eq!(
        texts_within(cx, window, QUEUED_REASON_ID),
        ["Waiting for a free agent slot."]
    );
}
