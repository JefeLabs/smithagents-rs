//! Headless checks of the form that asks for typed inputs: a control for
//! each field named by its label, what was typed read back as the values to
//! send, a record field that lists its resource's records by title and
//! sends the id (and says when its choices load, could not be read, or are
//! cut), and the problems drawn under their fields.
//!
//! Every shell here is offline and connected, its tool commands a
//! [`FakeTools`]; a wait is the test executor's clock. The form is shown in
//! a dialog of the test's own.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::tools::{item, page, FakeTools, ToolCall};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, ElementId, Entity, ParentElement as _, Role, TestAppContext, WindowHandle,
};
use serde_json::{json, Value};
use smithagents_app::form_vm::{action_fields, Problem, CHOICES_CUT_TEXT, CHOICES_UNREAD_TEXT};
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_app::table_vm::LOADING_TEXT;
use smithagents_app::view_models::{DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use smithagents_app::views::input_form::{
    form_choice_id, form_control_id, form_note_id, form_problem_id, form_retry_id, InputForm,
};
use smithagents_client::PluginItemsParams;
use smithagents_core::action::InputInfo;
use smithagents_core::plugin::EnumValueInfo;

const TIMEOUT: Duration = Duration::from_secs(5);

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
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
    .unwrap();
    out.unwrap()
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// What the element `id` reads to assistive technology: a `Label`'s text
/// (its value), else its name; `None` when it is not drawn.
fn text(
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

/// The name of the element `id`: what it is called, not what it holds.
fn name(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.label().map(str::to_owned))
    })
}

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Clicks the field `id`, which gives it the focus, and types `typed`.
fn type_into(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    typed: &str,
) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.click(id, cx);
        window.input(typed, cx);
    });
    frame(cx, window);
}

/// Opens the menu of the button `id` and chooses its entry `entry`.
fn choose(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    entry: ElementId,
) {
    click(cx, window, id);
    with_window(cx, window, |window, cx| {
        window.within("popup-menu").click(entry, cx)
    });
    frame(cx, window);
}

/// The titles of the open menu's entries, in order.
fn menu(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    with_window(cx, window, |window, _| {
        window
            .within("popup-menu")
            .find_all_by_role(Role::Group)
            .iter()
            .filter_map(|entry| entry.label().map(str::to_owned))
            .collect()
    })
}

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    tools: Rc<FakeTools>,
}

/// An offline, connected shell whose tool commands are [`Opened::tools`] and
/// whose command timeout is [`TIMEOUT`].
fn open(cx: &mut TestAppContext) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let tools = Rc::new(FakeTools::default());
    let mut options = ShellOptions {
        tool_commands: Some(tools.clone()),
        command_timeout: Some(TIMEOUT),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        state,
        tools,
    }
}

/// Makes the form of `inputs` and shows it in a dialog.
fn show(cx: &mut TestAppContext, opened: &Opened, inputs: &[InputInfo]) -> Entity<InputForm> {
    let state = opened.state.clone();
    let fields = action_fields("work", inputs);
    let form = cx
        .update_window(opened.window.into(), |_, window, cx| {
            let services = state.read(cx).services().clone();
            let form = cx.new(|cx| InputForm::new(services, fields, window, cx));
            let shown = form.clone();
            window.open_dialog(cx, move |dialog, _, _| dialog.child(shown.clone()));
            form
        })
        .unwrap();
    frame(cx, opened.window);
    form
}

fn values(cx: &mut TestAppContext, form: &Entity<InputForm>) -> Result<Value, Vec<Problem>> {
    form.read_with(cx, |form, cx| form.values(cx))
}

fn input(key: &str, label: &str, ty: &str) -> InputInfo {
    InputInfo {
        key: key.into(),
        label: label.into(),
        ty: ty.into(),
        multiline: false,
        required: false,
        values: Vec::new(),
        options_from: None,
    }
}

fn value(value: &str, label: &str) -> EnumValueInfo {
    EnumValueInfo {
        value: value.into(),
        label: label.into(),
        tone: None,
        category: None,
    }
}

fn area() -> InputInfo {
    InputInfo {
        options_from: Some("area".into()),
        ..input("area", "Area", "text")
    }
}

fn items_call() -> ToolCall {
    ToolCall::Items {
        plugin: "work".into(),
        resource: "area".into(),
        params: PluginItemsParams {
            limit: Some(200),
            sort: Some("title".into()),
            ..Default::default()
        },
    }
}

#[gpui_kit::test]
fn a_form_draws_a_control_for_each_field_and_reads_back_what_was_typed(cx: &mut TestAppContext) {
    let opened = open(cx);
    let form = show(
        cx,
        &opened,
        &[
            InputInfo {
                multiline: true,
                required: true,
                ..input("body", "Comment", "text")
            },
            input("count", "Count", "number"),
            input("draft", "Draft", "bool"),
            InputInfo {
                required: true,
                values: vec![value("open", "Open"), value("closed", "Closed")],
                ..input("state", "State", "enum")
            },
            input("labels", "Labels", "tags"),
        ],
    );
    // Each control is named by its field's label.
    for (key, label) in [
        ("body", "Comment"),
        ("count", "Count"),
        ("draft", "Draft"),
        ("state", "State"),
        ("labels", "Labels"),
    ] {
        assert_eq!(
            name(cx, opened.window, form_control_id(key)).as_deref(),
            Some(label),
            "{key}"
        );
    }
    // Nothing typed yet: the required fields are problems, and the unticked
    // box is sent.
    let problems = values(cx, &form).unwrap_err();
    assert_eq!(
        problems.iter().map(|p| p.key.as_str()).collect::<Vec<_>>(),
        ["body", "state"]
    );
    type_into(cx, opened.window, form_control_id("body"), "hello");
    type_into(cx, opened.window, form_control_id("count"), "7");
    type_into(cx, opened.window, form_control_id("labels"), "a, b");
    click(cx, opened.window, form_control_id("draft"));
    choose(
        cx,
        opened.window,
        form_control_id("state"),
        form_choice_id("state", 1),
    );
    // The chosen entry is the one checked when the menu opens again.
    click(cx, opened.window, form_control_id("state"));
    assert_eq!(
        with_window(cx, opened.window, |window, _| {
            window
                .within("popup-menu")
                .find_all_by_role(Role::MenuItem)
                .iter()
                .map(|entry| entry.checked() == Some(true))
                .collect::<Vec<_>>()
        }),
        [false, true]
    );
    press(cx, opened.window, "escape");
    assert_eq!(
        values(cx, &form).unwrap(),
        json!({"body": "hello", "count": 7, "draft": true, "state": "closed", "labels": ["a", "b"]})
    );
    // Unticking sends false, not nothing.
    click(cx, opened.window, form_control_id("draft"));
    assert_eq!(values(cx, &form).unwrap()["draft"], json!(false));
    // The reads sent nothing to the daemon.
    assert!(opened.tools.calls.borrow().is_empty());
}

#[gpui_kit::test]
fn an_optional_choice_lists_none_first_and_a_required_one_does_not(cx: &mut TestAppContext) {
    let opened = open(cx);
    let states = vec![value("open", "Open"), value("closed", "Closed")];
    let form = show(
        cx,
        &opened,
        &[
            InputInfo {
                values: states.clone(),
                ..input("state", "State", "enum")
            },
            InputInfo {
                required: true,
                values: states,
                ..input("kind", "Kind", "enum")
            },
        ],
    );
    click(cx, opened.window, form_control_id("state"));
    assert_eq!(menu(cx, opened.window), ["None", "Open", "Closed"]);
    with_window(cx, opened.window, |window, cx| {
        window
            .within("popup-menu")
            .click(form_choice_id("state", 2), cx)
    });
    frame(cx, opened.window);
    assert_eq!(values(cx, &form).unwrap_err()[0].key, "kind");
    // Choosing None again takes the choice back.
    choose(
        cx,
        opened.window,
        form_control_id("state"),
        form_choice_id("state", 0),
    );
    choose(
        cx,
        opened.window,
        form_control_id("kind"),
        form_choice_id("kind", 0),
    );
    assert_eq!(values(cx, &form).unwrap(), json!({"kind": "open"}));
}

#[gpui_kit::test]
fn a_record_field_lists_its_resources_records_by_title_and_sends_the_id(cx: &mut TestAppContext) {
    let opened = open(cx);
    let form = show(cx, &opened, &[area()]);
    assert_eq!(opened.tools.calls.borrow().last(), Some(&items_call()));
    assert_eq!(opened.tools.calls.borrow().len(), 1);
    assert_eq!(
        text(cx, opened.window, form_note_id("area")).as_deref(),
        Some(LOADING_TEXT)
    );
    opened.tools.answer_items(Ok(page(
        vec![
            item("area-1", "Docs", json!({})),
            item("area-2", "Site", json!({})),
        ],
        Some("next"),
    )));
    frame(cx, opened.window);
    assert_eq!(
        text(cx, opened.window, form_note_id("area")).as_deref(),
        Some(CHOICES_CUT_TEXT)
    );
    assert_eq!(CHOICES_CUT_TEXT, "Only the first 200 are listed.");
    click(cx, opened.window, form_control_id("area"));
    assert_eq!(menu(cx, opened.window), ["None", "Docs", "Site"]);
    with_window(cx, opened.window, |window, cx| {
        window
            .within("popup-menu")
            .click(form_choice_id("area", 2), cx)
    });
    frame(cx, opened.window);
    // The id is sent; the title is what is read.
    assert_eq!(values(cx, &form).unwrap(), json!({"area": "area-2"}));
    // The choices are read once, however often the form is drawn.
    assert_eq!(opened.tools.calls.borrow().len(), 1);
}

#[gpui_kit::test]
fn a_page_with_no_next_has_no_note_and_an_empty_one_lists_nothing(cx: &mut TestAppContext) {
    let opened = open(cx);
    let form = show(cx, &opened, &[area()]);
    opened
        .tools
        .answer_items(Ok(page(vec![item("area-1", "Docs", json!({}))], None)));
    frame(cx, opened.window);
    assert!(!drawn(cx, opened.window, form_note_id("area")));
    assert_eq!(values(cx, &form).unwrap(), json!({}));
}

#[gpui_kit::test]
fn a_failed_read_says_why_and_try_again_reads_once_more(cx: &mut TestAppContext) {
    let opened = open(cx);
    let form = show(cx, &opened, &[area()]);
    opened.tools.answer_items(Err(FakeTools::api_error(
        500,
        "internal",
        "the store failed",
    )));
    frame(cx, opened.window);
    assert_eq!(
        text(cx, opened.window, form_note_id("area")).as_deref(),
        Some("The choices could not be read: the store failed")
    );
    // Never an empty list that looks like no choices: the control offers none.
    assert!(drawn(cx, opened.window, form_retry_id("area")));
    assert_eq!(opened.tools.calls.borrow().len(), 1);
    click(cx, opened.window, form_retry_id("area"));
    assert_eq!(opened.tools.calls.borrow().len(), 2);
    assert_eq!(opened.tools.calls.borrow().last(), Some(&items_call()));
    assert_eq!(
        text(cx, opened.window, form_note_id("area")).as_deref(),
        Some(LOADING_TEXT)
    );
    assert!(!drawn(cx, opened.window, form_retry_id("area")));
    opened
        .tools
        .answer_items(Ok(page(vec![item("area-1", "Docs", json!({}))], None)));
    frame(cx, opened.window);
    assert!(!drawn(cx, opened.window, form_note_id("area")));
    choose(
        cx,
        opened.window,
        form_control_id("area"),
        form_choice_id("area", 1),
    );
    assert_eq!(values(cx, &form).unwrap(), json!({"area": "area-1"}));
}

#[gpui_kit::test]
fn a_read_with_no_answer_says_so_and_a_form_with_no_link_says_it_is_not_connected(
    cx: &mut TestAppContext,
) {
    let opened = open(cx);
    show(cx, &opened, &[area()]);
    cx.executor().advance_clock(TIMEOUT);
    frame(cx, opened.window);
    assert_eq!(
        text(cx, opened.window, form_note_id("area")),
        Some(format!("{CHOICES_UNREAD_TEXT}{DAEMON_SILENT_TEXT}"))
    );
    // The timed out call's sender is first in the queue: answer it first.
    click(cx, opened.window, form_retry_id("area"));
    opened.tools.answer_items(Ok(page(Vec::new(), None)));
    opened
        .tools
        .answer_items(Ok(page(vec![item("area-1", "Docs", json!({}))], None)));
    frame(cx, opened.window);
    assert!(!drawn(cx, opened.window, form_note_id("area")));

    // A shell with no tool commands asks nothing.
    cx.update(|_| {});
    let model = {
        let mut model = smithagents_app::model::ShellModel::new();
        model.apply(Action::ConnectionChanged(Connection::Connected));
        model
    };
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            ..Default::default()
        },
        (1200., 800.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let bare = Opened {
        window,
        state,
        tools: Rc::new(FakeTools::default()),
    };
    show(cx, &bare, &[area()]);
    assert_eq!(
        text(cx, window, form_note_id("area")),
        Some(format!("{CHOICES_UNREAD_TEXT}{NOT_CONNECTED_TEXT}"))
    );
}

#[gpui_kit::test]
fn problems_are_drawn_under_their_fields_and_an_unknown_type_cannot_be_submitted(
    cx: &mut TestAppContext,
) {
    let opened = open(cx);
    let form = show(
        cx,
        &opened,
        &[InputInfo {
            required: true,
            ..input("body", "Comment", "text")
        }],
    );
    assert!(form.read_with(cx, |form, _| form.can_submit()));
    assert!(!drawn(cx, opened.window, form_problem_id("body")));
    let problems = values(cx, &form).unwrap_err();
    form.update(cx, |form, cx| form.show_problems(problems, cx));
    frame(cx, opened.window);
    assert_eq!(
        text(cx, opened.window, form_problem_id("body")).as_deref(),
        Some("Comment is required.")
    );
    // Showing none takes them away.
    form.update(cx, |form, cx| form.show_problems(Vec::new(), cx));
    frame(cx, opened.window);
    assert!(!drawn(cx, opened.window, form_problem_id("body")));

    let unknown = show(
        cx,
        &opened,
        &[
            input("colour", "Colour", "colour"),
            input("title", "Title", "text"),
        ],
    );
    assert!(!unknown.read_with(cx, |form, _| form.can_submit()));
    assert_eq!(
        text(cx, opened.window, form_problem_id("colour")).as_deref(),
        Some("This version of the app cannot ask for Colour.")
    );
    // It is never sent: the form's values are its problem.
    assert_eq!(values(cx, &unknown).unwrap_err()[0].key, "colour");
    // The first box takes the focus on request.
    with_window(cx, opened.window, |window, cx| {
        unknown.update(cx, |form, cx| form.focus_first(window, cx))
    });
    frame(cx, opened.window);
    assert!(with_window(cx, opened.window, |window, _| {
        window.find(form_control_id("title")).focused() == Some(true)
    }));
}
