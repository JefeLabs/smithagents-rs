//! The card's Sign-ins button, the label on the runtime's line, and the
//! popover the button opens. Headless (`#[gpui_kit::test]`): the root over
//! shells whose sign-in commands are a `FakeSignIns` of their own, no daemon,
//! no `ssh`, nothing real. The overview is the sign-in fixtures': Claude Code
//! (labelled "Max (personal)"), a vault that is signed in and GitHub, which
//! is not.

mod common;

use std::time::Duration;

use common::page::{click, drawn, frame, has_focus, name, open_with, press, shell_state};
use common::root::{no_remote, offline_shells_with_sign_ins, BuiltSignIns};
use common::sign_ins::{sign_ins_overview, SignInCall};
use gpui_kit::base::{test_support, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, size, AppContext as _, ElementId, Entity, InputEvent as _, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, TestAppContext, WindowHandle,
};
use serde_json::{json, Value};
use smithagents_app::app_root::AppRoot;
use smithagents_app::model::{Action, Connection};
use smithagents_app::sign_ins_vm::{SIGN_INS_NOT_SAID_TEXT, SIGN_OUT_LABEL};
use smithagents_app::view_models::{LeftPaneMode, SettingsSection, NOT_CONNECTED_TEXT};
use smithagents_app::views::settings::{section_header_id, section_id};
use smithagents_app::views::sign_ins::{
    sign_in_row_id, sign_out_cancel_id, sign_out_open_id, sign_out_question_id, SignInPlace,
};
use smithagents_app::views::workspaces::{
    CARD_MARKER_ID, CARD_RUNTIME_ID, CARD_RUNTIME_MARKER_ID, CARD_SIGN_INS_ID, RUNTIME_INFO_ID,
    SIGN_INS_POPOVER_CHECK_ALL_ID, SIGN_INS_POPOVER_ID, SIGN_INS_POPOVER_RUNTIME_ID,
    SIGN_INS_POPOVER_SETTINGS_ID, SIGN_INS_POPOVER_UNKNOWN_ID,
};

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
    assert_eq!(SIGN_OUT_LABEL, "Sign out");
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
fn a_popover_open_when_the_card_turns_compact_goes(cx: &mut TestAppContext) {
    let opened = open(cx, Value::Null);
    let window = opened.window;
    click(cx, window, CARD_SIGN_INS_ID);
    assert!(drawn(cx, window, SIGN_INS_POPOVER_ID));
    compact(cx, &opened);
    assert!(!drawn(cx, window, SIGN_INS_POPOVER_ID));
}
