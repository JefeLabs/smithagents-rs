//! Headless checks of the fields sheet, opened by `Edit fields…` in a tool
//! view's heading: it names the runtime whose daemon keeps what is changed,
//! reads the plugin's overrides, the daemon's words and the `status` field's
//! values, lists every stored override with its `Remove`, gives a role or a
//! category and saves the whole set. Every outcome of a save is said, and
//! only a refusal or silence keeps what was typed.
//!
//! Every shell here is offline and connected, in a window tall enough that
//! every row a test presses is in view, its tool commands a [`FakeTools`] (for
//! the values) and its vocabulary commands a [`FakeVocabulary`]. Kit names
//! are imported one by one: with `test-support` on, a glob import would bring
//! in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::tools::{github_status, item, page, FakeTools, ToolCall};
use common::ui::open_shell_options;
use common::vocabulary::{host_vocabulary, FakeVocabulary, VocabularyCall};
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, ElementId, Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, ScrollDelta, TestAppContext, WindowHandle,
};
use serde_json::json;
use smithagents_app::fields_vm::{
    not_rebuilt_text, CHANGED_TEXT, READING_TEXT, SAVE_SILENT_TEXT, VALUES_UNREAD_TEXT,
    WORDS_READING_TEXT,
};
use smithagents_app::link::{LinkError, ToolCommands, VocabularyCommands, VocabularySaved};
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::ShellState;
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::view_models::{StatusKind, DAEMON_SILENT_TEXT};
use smithagents_app::views::fields_sheet::{
    fields_add_id, fields_category_choice_id, fields_category_id, fields_entry_id,
    fields_entry_remove_id, fields_role_choice_id, fields_role_id, fields_row_id,
    FIELDS_ADD_BUTTON_ID, FIELDS_CANCEL_ID, FIELDS_CONTEXT_ID, FIELDS_NOTE_BOX_ID, FIELDS_NOTE_ID,
    FIELDS_NOTE_MORE_ID, FIELDS_NOT_APPLIED_ID, FIELDS_NO_ENTRIES_ID, FIELDS_SAVE_ID,
    FIELDS_SHEET_CHROME, FIELDS_SHEET_ID, FIELDS_SHEET_TITLE_ID, FIELDS_STATE_BOX_ID,
    FIELDS_STATE_ID, FIELDS_STATE_MORE_ID, FIELDS_VALUES_NOTE_ID, FIELDS_WORDS_ID,
};
use smithagents_app::views::input_form::{form_choice_id, form_control_id, form_problem_id};
use smithagents_app::views::tool_view::{TOOL_ACTIONS_ID, TOOL_CLOSE_ID, TOOL_EDIT_FIELDS_ID};
use smithagents_app::workspaces::{Place, Runtime, Workspace, WorkspaceId};
use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};
use smithagents_core::plugin::{ValuesPage, Vocabulary};

const TIMEOUT: Duration = Duration::from_secs(5);

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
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
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    out.unwrap_or_else(|| panic!("the window's closure did not run"))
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

fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// What the element `id` reads to assistive technology: a `Label`'s text
/// (its value), else its name; `None` when it is not drawn.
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

/// Whether the element `id` is disabled (an element that says nothing of it
/// is not); `None` when it is not drawn.
fn disabled(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<bool> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .map(|element| element.disabled() == Some(true))
    })
}

fn dialog_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    with_window(cx, window, |window, cx| window.has_active_dialog(cx))
}

/// A left click at `at` on the frame as last drawn.
fn click_at(window: &mut gpui_kit::Window, at: Point<Pixels>, cx: &mut gpui_kit::App) {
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
}

/// The left edge of the element `id`.
fn x_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> f32 {
    let id = id.into();
    with_window(cx, window, |window, _| {
        f32::from(window.find(id).bounds().origin.x)
    })
}

/// A set of overrides read from JSON.
fn overrides(value: serde_json::Value) -> VocabularyOverrides {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("not a set of overrides: {e}"))
}

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    tools: Rc<FakeTools>,
    vocab: Rc<FakeVocabulary>,
}

impl Opened {
    /// Handles to the same shell.
    fn again(&self) -> Opened {
        Opened {
            window: self.window,
            state: self.state.clone(),
            tools: self.tools.clone(),
            vocab: self.vocab.clone(),
        }
    }
}

/// What the status bar says.
fn status_text(cx: &mut TestAppContext, o: &Opened) -> Option<String> {
    o.state
        .read_with(cx, |state, _| state.status_message())
        .map(|message| message.text)
}

/// A shell with `github:issues` open, its shown runtime named `build box`,
/// in a 1200x1600 window, the model saying `connection`.
fn shell_with_issues(cx: &mut TestAppContext, connection: Connection) -> Opened {
    shell_sized(cx, connection, 1600.)
}

/// [`shell_with_issues`] in a window `height` high.
fn shell_sized(cx: &mut TestAppContext, connection: Connection, height: f32) -> Opened {
    cx.update(|cx| cx.set_reduce_motion(true));
    let tools = Rc::new(FakeTools::default());
    let vocab = Rc::new(FakeVocabulary::default());
    let mut options = ShellOptions {
        tool_commands: Some(tools.clone() as Rc<dyn ToolCommands>),
        vocabulary_commands: Some(vocab.clone() as Rc<dyn VocabularyCommands>),
        command_timeout: Some(TIMEOUT),
        ..Default::default()
    };
    options.model.apply(Action::ConnectionChanged(connection));
    let (window, shell) = open_shell_options(cx, options, (1200., height));
    let (state, services) = shell.read_with(cx, |shell: &Shell, _| {
        (shell.state().clone(), shell.services().clone())
    });
    frame(cx, window);
    let id = WorkspaceId::random();
    let mut runtime = Runtime::first_of(&id, Place::ThisComputer);
    runtime.name = Some("build box".into());
    let workspace = Workspace::new(id, "Studio".into(), runtime.clone());
    services.meta.update(cx, |meta, cx| {
        meta.set_workspace(workspace, &runtime.id, cx)
    });
    let status = github_status();
    let tools_listed = status.tools.clone();
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![status],
                tools: tools_listed,
            },
            cx,
        )
    });
    frame(cx, window);
    click(cx, window, tool_button_id("github:issues"));
    Opened {
        window,
        state,
        tools,
        vocab,
    }
}

/// The connection of `o` comes up.
fn connect(cx: &mut TestAppContext, o: &Opened) {
    o.state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(Connection::Connected), cx)
    });
    frame(cx, o.window);
}

/// `Edit fields…` pressed on a connected shell; nothing answered yet.
fn sheet_asked(cx: &mut TestAppContext) -> Opened {
    sheet_asked_in(cx, 1600.)
}

/// [`sheet_asked`] in a window `height` high.
fn sheet_asked_in(cx: &mut TestAppContext, height: f32) -> Opened {
    let o = shell_sized(cx, Connection::Connected, height);
    o.tools.answer_items(Ok(page(
        vec![item(
            "github.com/octo/alpha#7",
            "Crash on save",
            json!({"repository": "github.com/octo/alpha", "status": "open", "author": "octo"}),
        )],
        None,
    )));
    frame(cx, o.window);
    click(cx, o.window, TOOL_EDIT_FIELDS_ID);
    o
}

/// `Edit fields…` pressed again on the shell of `o`.
fn sheet_asked_again(cx: &mut TestAppContext, o: &Opened) -> Opened {
    click(cx, o.window, TOOL_EDIT_FIELDS_ID);
    o.again()
}

/// The sheet open, its three reads answered: `vocabulary`, the daemon's
/// words, and the values `open` and `triaged`.
fn opened_sheet_with(cx: &mut TestAppContext, vocabulary: PluginVocabulary) -> Opened {
    let o = sheet_asked(cx);
    o.vocab.answer_vocabulary(Ok(vocabulary));
    o.vocab.answer_host_vocabulary(Ok(host_vocabulary()));
    o.tools.answer_values(Ok(ValuesPage {
        values: vec!["open".into(), "triaged".into()],
        more: false,
    }));
    frame(cx, o.window);
    o
}

fn opened_sheet(cx: &mut TestAppContext) -> Opened {
    opened_sheet_with(cx, PluginVocabulary::default())
}

#[gpui_kit::test]
fn edit_fields_opens_the_sheet_on_the_view_s_resource_and_names_its_runtime(
    cx: &mut TestAppContext,
) {
    let o = opened_sheet(cx);
    assert_eq!(
        label_of(cx, o.window, FIELDS_SHEET_TITLE_ID).as_deref(),
        Some("Fields of Issues")
    );
    assert_eq!(
        label_of(cx, o.window, FIELDS_CONTEXT_ID).as_deref(),
        Some("Runtime: build box\nWhat you change here is kept by this runtime's daemon for GitHub. Another runtime keeps its own.")
    );
    assert_eq!(
        o.vocab.sent()[..2],
        [
            VocabularyCall::Vocabulary {
                plugin: "github".into()
            },
            VocabularyCall::HostVocabulary
        ]
    );
    assert!(o
        .tools
        .calls
        .borrow()
        .iter()
        .any(|c| matches!(c, ToolCall::Values { field, .. } if field == "status")));
    assert_eq!(
        label_of(cx, o.window, fields_role_id("status")).as_deref(),
        Some("status")
    );
    assert_eq!(
        disabled(cx, o.window, FIELDS_SAVE_ID),
        Some(true),
        "nothing changed yet"
    );
}

#[gpui_kit::test]
fn a_role_and_a_category_are_given_and_saved_whole(cx: &mut TestAppContext) {
    let o = opened_sheet(cx);
    click(cx, o.window, fields_role_id("author"));
    click(cx, o.window, fields_role_choice_id("author", "assignee"));
    click(cx, o.window, fields_category_id(3)); // "triaged", seen, not listed
    click(cx, o.window, fields_category_choice_id(3, "doing"));
    assert_eq!(
        label_of(cx, o.window, fields_entry_id(0)).as_deref(),
        Some("Role of author in issue: assignee")
    );
    click(cx, o.window, FIELDS_SAVE_ID);
    let (plugin, expected, sent) = o.vocab.saves().pop().unwrap();
    assert_eq!(
        (plugin.as_str(), expected),
        ("github", VocabularyOverrides::default())
    );
    assert_eq!(
        sent,
        overrides(json!({"resources": [{"kind": "issue",
        "fields": [{"key": "author", "role": "assignee"}],
        "values": [{"field": "status", "value": "triaged", "category": "doing"}]}]}))
    );
    o.vocab
        .answer_save(Ok(VocabularySaved::Saved(PluginVocabulary {
            overrides: sent,
            ..Default::default()
        })));
    frame(cx, o.window);
    assert!(!dialog_open(cx, o.window));
    assert_eq!(
        status_text(cx, &o).as_deref(),
        Some("Saved the fields of Issues.")
    );
}

/// Clicks the box `id`, which gives it the focus, and types `typed`.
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

/// Fills the `Add a field` form: the key and the label typed, the type chosen
/// by its place in the menu and, when `role` is given, the role by its place
/// (the menu lists `None` first).
fn fill_add_form(
    cx: &mut TestAppContext,
    o: &Opened,
    key: &str,
    label: &str,
    ty: usize,
    role: Option<usize>,
) {
    type_into(cx, o.window, form_control_id("key"), key);
    type_into(cx, o.window, form_control_id("label"), label);
    click(cx, o.window, form_control_id("type"));
    click(cx, o.window, form_choice_id("type", ty));
    if let Some(role) = role {
        click(cx, o.window, form_control_id("role"));
        click(cx, o.window, form_choice_id("role", role));
    }
}

#[gpui_kit::test]
fn a_field_typed_into_the_form_is_added_listed_and_saved(cx: &mut TestAppContext) {
    let o = opened_sheet(cx);
    assert!(drawn(cx, o.window, fields_add_id()), "the form is drawn");
    assert_eq!(
        label_of(cx, o.window, fields_add_id()).as_deref(),
        Some("Add a field")
    );
    // Type `text` (the first of the seven types) and `assignee` (the sixth
    // role, after `None`).
    fill_add_form(cx, &o, "team", "Team", 0, Some(6));
    click(cx, o.window, FIELDS_ADD_BUTTON_ID);
    assert_eq!(
        label_of(cx, o.window, fields_row_id("team")).as_deref(),
        Some("Team: team · text, assignee, Added")
    );
    assert_eq!(
        label_of(cx, o.window, fields_entry_id(0)).as_deref(),
        Some("Field team of issue: Team, text, role assignee")
    );
    // The form is built again, empty: pressing Add says what each box needs.
    click(cx, o.window, FIELDS_ADD_BUTTON_ID);
    assert_eq!(
        label_of(cx, o.window, form_problem_id("key")).as_deref(),
        Some("Key is required.")
    );
    assert_eq!(
        label_of(cx, o.window, form_problem_id("label")).as_deref(),
        Some("Label is required.")
    );
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(
        o.vocab
            .saves()
            .pop()
            .map(|(_, expected, sent)| (expected, sent)),
        Some((
            VocabularyOverrides::default(),
            overrides(json!({"resources": [{"kind": "issue",
                "fields": [{"key": "team", "label": "Team", "type": "text", "role": "assignee"}]}]}))
        ))
    );
}

#[gpui_kit::test]
fn a_refused_add_draws_its_problems_under_the_boxes_and_adds_nothing(cx: &mut TestAppContext) {
    let o = opened_sheet(cx);
    // A key and a type, no label: the form says what is missing.
    type_into(cx, o.window, form_control_id("key"), "team");
    click(cx, o.window, form_control_id("type"));
    click(cx, o.window, form_choice_id("type", 0));
    click(cx, o.window, FIELDS_ADD_BUTTON_ID);
    assert_eq!(
        label_of(cx, o.window, form_problem_id("label")).as_deref(),
        Some("Label is required.")
    );
    assert!(!drawn(cx, o.window, form_problem_id("key")));
    assert!(drawn(cx, o.window, FIELDS_NO_ENTRIES_ID), "nothing added");
    // The label typed, a `number` type and a role no number field may have:
    // the problem is under the role, and the first one is gone.
    type_into(cx, o.window, form_control_id("label"), "Team");
    click(cx, o.window, form_control_id("type"));
    click(cx, o.window, form_choice_id("type", 1));
    click(cx, o.window, form_control_id("role"));
    click(cx, o.window, form_choice_id("role", 6));
    click(cx, o.window, FIELDS_ADD_BUTTON_ID);
    assert_eq!(
        label_of(cx, o.window, form_problem_id("role")).as_deref(),
        Some("A field of this type cannot have this role.")
    );
    assert!(!drawn(cx, o.window, form_problem_id("label")));
    assert!(!drawn(cx, o.window, fields_row_id("team")));
    assert!(drawn(cx, o.window, FIELDS_NO_ENTRIES_ID), "nothing added");
    assert_eq!(disabled(cx, o.window, FIELDS_SAVE_ID), Some(true));
    // What was typed stays: the type changed, the same boxes are added.
    click(cx, o.window, form_control_id("type"));
    click(cx, o.window, form_choice_id("type", 0));
    click(cx, o.window, FIELDS_ADD_BUTTON_ID);
    assert_eq!(
        label_of(cx, o.window, fields_row_id("team")).as_deref(),
        Some("Team: team · text, assignee, Added")
    );
    assert!(!drawn(cx, o.window, form_problem_id("role")));
}

#[gpui_kit::test]
fn adding_is_off_while_a_save_is_out(cx: &mut TestAppContext) {
    let o = opened_sheet(cx);
    click(cx, o.window, fields_role_id("author"));
    click(cx, o.window, fields_role_choice_id("author", "assignee"));
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(
        disabled(cx, o.window, FIELDS_ADD_BUTTON_ID),
        Some(true),
        "what is sent is what the draft holds"
    );
    o.vocab.answer_save(Err(FakeTools::api_error(
        400,
        "invalid_vocabulary",
        "refused",
    )));
    frame(cx, o.window);
    assert_eq!(disabled(cx, o.window, FIELDS_ADD_BUTTON_ID), Some(false));
}

#[gpui_kit::test]
fn a_save_the_daemon_could_not_fully_rebuild_closes_and_says_so(cx: &mut TestAppContext) {
    let o = opened_sheet(cx);
    click(cx, o.window, fields_role_id("author"));
    click(cx, o.window, fields_role_choice_id("author", "assignee"));
    click(cx, o.window, FIELDS_SAVE_ID);
    let sentence = "the overrides are saved, but the stored values could not be rebuilt; the next start rebuilds them";
    o.vocab
        .answer_save(Ok(VocabularySaved::NotRebuilt(sentence.into())));
    frame(cx, o.window);
    assert!(!dialog_open(cx, o.window));
    let said = o.state.read_with(cx, |s, _| s.status_message());
    assert_eq!(
        said.as_ref().map(|m| m.text.as_str()),
        Some(not_rebuilt_text("Issues", sentence).as_str())
    );
    assert_eq!(said.map(|m| m.kind), Some(StatusKind::Error));
}

#[gpui_kit::test]
fn enter_and_an_outside_click_save_and_close_nothing_but_escape_and_cancel_close(
    cx: &mut TestAppContext,
) {
    let o = opened_sheet(cx);
    press(cx, o.window, "enter");
    assert!(dialog_open(cx, o.window), "Enter closes nothing");
    click(cx, o.window, fields_role_id("author"));
    click(cx, o.window, fields_role_choice_id("author", "assignee"));
    press(cx, o.window, "enter");
    with_window(cx, o.window, |window, cx| {
        let sheet = window.find(FIELDS_SHEET_ID).bounds();
        assert!(sheet.left() > Pixels::from(120.), "the dialog is centred");
        click_at(window, Point::new(Pixels::from(100.), sheet.center().y), cx)
    });
    frame(cx, o.window);
    assert!(dialog_open(cx, o.window), "an outside click closes nothing");
    assert!(o.vocab.saves().is_empty(), "Enter sends nothing");
    assert_eq!(
        label_of(cx, o.window, fields_entry_id(0)).as_deref(),
        Some("Role of author in issue: assignee"),
        "and what was typed stays"
    );
    click(cx, o.window, FIELDS_CANCEL_ID);
    assert!(!dialog_open(cx, o.window), "Cancel closes it");
    let o = sheet_asked_again(cx, &o);
    assert!(dialog_open(cx, o.window));
    press(cx, o.window, "escape");
    assert!(!dialog_open(cx, o.window), "Escape closes it");
}

#[gpui_kit::test]
fn a_set_changed_meanwhile_is_said_and_save_stays_off(cx: &mut TestAppContext) {
    let o = opened_sheet(cx);
    click(cx, o.window, fields_role_id("author"));
    click(cx, o.window, fields_role_choice_id("author", "assignee"));
    click(cx, o.window, FIELDS_SAVE_ID);
    o.vocab
        .answer_save(Ok(VocabularySaved::Changed(PluginVocabulary::default())));
    frame(cx, o.window);
    assert!(dialog_open(cx, o.window));
    assert_eq!(
        label_of(cx, o.window, FIELDS_NOTE_ID).as_deref(),
        Some(CHANGED_TEXT)
    );
    assert_eq!(disabled(cx, o.window, FIELDS_SAVE_ID), Some(true));
    click(cx, o.window, fields_role_id("labels"));
    click(cx, o.window, fields_role_choice_id("labels", "labels"));
    assert_eq!(
        disabled(cx, o.window, FIELDS_SAVE_ID),
        Some(true),
        "a further change does not turn it on"
    );
    assert_eq!(o.vocab.saves().len(), 1);
}

#[gpui_kit::test]
fn a_refusal_and_silence_keep_the_sheet_and_what_was_typed(cx: &mut TestAppContext) {
    let o = opened_sheet(cx); // its command timeout is TIMEOUT (5 s), given in ShellOptions
    click(cx, o.window, fields_role_id("author"));
    click(cx, o.window, fields_role_choice_id("author", "assignee"));
    click(cx, o.window, FIELDS_SAVE_ID);
    // While it is out the roles, categories and Remove are off too, so what
    // was sent is what the draft holds.
    assert_eq!(disabled(cx, o.window, fields_role_id("labels")), Some(true));
    assert_eq!(disabled(cx, o.window, fields_category_id(3)), Some(true));
    assert_eq!(
        disabled(cx, o.window, fields_entry_remove_id(0)),
        Some(true)
    );
    // While it is out: Cancel and Escape close nothing, Save sends nothing.
    click(cx, o.window, FIELDS_CANCEL_ID);
    press(cx, o.window, "escape");
    click(cx, o.window, FIELDS_SAVE_ID);
    assert!(dialog_open(cx, o.window));
    assert_eq!(o.vocab.saves().len(), 1);
    let refusal = "resource \"issue\" field \"author\": another field has the role assignee";
    o.vocab.answer_save(Err(FakeTools::api_error(
        400,
        "invalid_vocabulary",
        refusal,
    )));
    frame(cx, o.window);
    assert_eq!(
        label_of(cx, o.window, FIELDS_NOTE_ID).as_deref(),
        Some(refusal)
    );
    assert_eq!(
        label_of(cx, o.window, fields_entry_id(0)).as_deref(),
        Some("Role of author in issue: assignee")
    );
    assert_eq!(disabled(cx, o.window, FIELDS_SAVE_ID), Some(false));
    click(cx, o.window, FIELDS_SAVE_ID);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_secs(1));
    frame(cx, o.window);
    assert_eq!(
        label_of(cx, o.window, FIELDS_NOTE_ID).as_deref(),
        Some(SAVE_SILENT_TEXT)
    );
    assert_eq!(
        disabled(cx, o.window, FIELDS_SAVE_ID),
        Some(false),
        "a whole-set replace may be sent again"
    );
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(o.vocab.saves().len(), 3);
    assert!(
        o.vocab
            .saves()
            .iter()
            .all(|(_, expected, _)| *expected == VocabularyOverrides::default()),
        "always over the set read"
    );
}

#[gpui_kit::test]
fn a_stored_entry_of_a_resource_no_tool_shows_is_listed_with_its_sentence_and_removed(
    cx: &mut TestAppContext,
) {
    let gone = overrides(
        json!({"resources": [{"kind": "gone", "fields": [{"key": "a", "role": "body"}]}]}),
    );
    let sentence = "resource \"gone\": the plugin declares no such resource";
    let o = opened_sheet_with(
        cx,
        PluginVocabulary {
            overrides: gone.clone(),
            not_honoured: vec![sentence.into()],
            notes: vec![],
        },
    );
    assert_eq!(
        label_of(cx, o.window, fields_entry_id(0)).as_deref(),
        Some("Role of a in gone: body")
    );
    assert!(label_of(cx, o.window, FIELDS_NOT_APPLIED_ID)
        .unwrap_or_default()
        .contains(sentence));
    click(cx, o.window, fields_entry_remove_id(0));
    assert!(drawn(cx, o.window, FIELDS_NO_ENTRIES_ID));
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(
        o.vocab
            .saves()
            .pop()
            .map(|(_, expected, sent)| (expected, sent)),
        Some((gone, VocabularyOverrides::default()))
    );
}

#[gpui_kit::test]
fn a_read_that_fails_draws_no_editor(cx: &mut TestAppContext) {
    let o = sheet_asked(cx); // Edit fields… pressed; nothing answered yet
    assert_eq!(
        label_of(cx, o.window, FIELDS_STATE_ID).as_deref(),
        Some(READING_TEXT)
    );
    o.vocab.answer_vocabulary(Err(FakeTools::api_error(
        404,
        "plugin_not_found",
        "no such plugin",
    )));
    o.vocab.answer_host_vocabulary(Ok(host_vocabulary()));
    o.tools.answer_values(Ok(ValuesPage {
        values: vec![],
        more: false,
    }));
    frame(cx, o.window);
    assert_eq!(
        label_of(cx, o.window, FIELDS_STATE_ID).as_deref(),
        Some("no such plugin")
    );
    assert!(!drawn(cx, o.window, fields_row_id("author")));
    assert!(!drawn(cx, o.window, FIELDS_SAVE_ID));
    press(cx, o.window, "escape");
    let o = sheet_asked_again(cx, &o); // pressed again on the same shell
    o.vocab.answer_vocabulary(Ok(PluginVocabulary::default()));
    o.vocab.answer_host_vocabulary(Ok(host_vocabulary()));
    o.tools
        .answer_values(Err(FakeTools::api_error(500, "internal", "internal error")));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, fields_row_id("author")));
    assert_eq!(
        label_of(cx, o.window, FIELDS_VALUES_NOTE_ID).as_deref(),
        Some(VALUES_UNREAD_TEXT)
    );
}

#[gpui_kit::test]
fn a_catalog_that_fails_leaves_removals(cx: &mut TestAppContext) {
    let stored = overrides(
        json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]}),
    );
    let o = sheet_asked(cx);
    o.vocab.answer_vocabulary(Ok(PluginVocabulary {
        overrides: stored.clone(),
        not_honoured: vec![],
        notes: vec![],
    }));
    o.vocab
        .answer_host_vocabulary(Err(FakeTools::api_error(500, "internal", "internal error")));
    o.tools.answer_values(Ok(ValuesPage {
        values: vec!["open".into(), "triaged".into()],
        more: false,
    }));
    frame(cx, o.window);
    assert_eq!(
        label_of(cx, o.window, FIELDS_STATE_ID).as_deref(),
        Some("internal error")
    );
    assert!(!drawn(cx, o.window, FIELDS_WORDS_ID));
    assert!(!drawn(cx, o.window, fields_add_id()), "no Add a field");
    assert_eq!(
        label_of(cx, o.window, fields_role_id("labels")),
        None,
        "no role offered"
    );
    assert_eq!(
        label_of(cx, o.window, fields_category_id(3)),
        None,
        "no category offered for `triaged`"
    );
    assert_eq!(
        label_of(cx, o.window, fields_role_id("author")).as_deref(),
        Some("assignee"),
        "a given role is text"
    );
    click(cx, o.window, fields_entry_remove_id(0));
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(
        o.vocab
            .saves()
            .pop()
            .map(|(_, expected, sent)| (expected, sent)),
        Some((stored, VocabularyOverrides::default()))
    );
}

/// Save and Cancel end inside the dialog, which keeps 16 px of padding and a
/// border under its content, and the dialog is inside a window `height` high.
fn assert_buttons_inside(cx: &mut TestAppContext, o: &Opened, height: f32) {
    with_window(cx, o.window, |window, _| {
        let surface = window.find("surface").bounds();
        let save = window.find(FIELDS_SAVE_ID).bounds();
        let cancel = window.find(FIELDS_CANCEL_ID).bounds();
        let limit = f32::from(surface.bottom());
        assert!(
            f32::from(save.bottom()) + 17. <= limit,
            "Save ends at {:?}, the surface at {limit}",
            save.bottom()
        );
        assert!(f32::from(cancel.bottom()) + 17. <= limit, "Cancel too");
        assert!(limit <= height - 16., "the surface is inside the window");
    });
}

/// The sheet open in a window `height` high on a plugin that stores one entry
/// and has `sentences` of the daemon's (about 40 make the body reach its
/// limit), the daemon's words answered with `words`.
fn sheet_with_a_body(
    cx: &mut TestAppContext,
    height: f32,
    words: Result<Vocabulary, LinkError>,
    sentences: usize,
) -> Opened {
    let stored = overrides(
        json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]}),
    );
    let sentences: Vec<String> = (0..sentences)
        .map(|n| format!("resource \"gone{n}\": the plugin declares no such resource"))
        .collect();
    let o = sheet_asked_in(cx, height);
    o.vocab.answer_vocabulary(Ok(PluginVocabulary {
        overrides: stored,
        not_honoured: sentences,
        notes: vec![],
    }));
    o.vocab.answer_host_vocabulary(words);
    o.tools.answer_values(Ok(ValuesPage {
        values: vec![],
        more: false,
    }));
    frame(cx, o.window);
    o
}

/// The body is scrolled by `by` pixels.
fn scroll_body(cx: &mut TestAppContext, o: &Opened, by: f32) {
    with_window(cx, o.window, |window, cx| {
        window.scroll(
            "fields-sheet-body",
            ScrollDelta::Pixels(Point::new(Pixels::from(0.), Pixels::from(-by))),
            cx,
        )
    });
    frame(cx, o.window);
}

#[gpui_kit::test]
fn the_buttons_stay_inside_the_dialog_whatever_the_body_holds(cx: &mut TestAppContext) {
    // 800 high, the body at its limit, the catalog failing (a state line
    // above the buttons) and a long refusal (a note above them).
    let o = sheet_with_a_body(
        cx,
        800.,
        Err(FakeTools::api_error(500, "internal", "internal error")),
        40,
    );
    // Before anything is pressed: the state line is drawn, the sheet is as
    // tall as the window leaves it, and the buttons are inside.
    assert!(
        drawn(cx, o.window, FIELDS_STATE_ID),
        "the catalog's failure is said"
    );
    with_window(cx, o.window, |window, _| {
        let sheet = f32::from(window.find(FIELDS_SHEET_ID).bounds().size.height);
        assert!(
            (sheet - (800. - FIELDS_SHEET_CHROME)).abs() < 1.,
            "the sheet is at its cap: {sheet}"
        );
    });
    assert_buttons_inside(cx, &o, 800.);
    // The stored entry is below the fields and the values: scroll to it.
    scroll_body(cx, &o, 450.);
    click(cx, o.window, fields_entry_remove_id(0));
    click(cx, o.window, FIELDS_SAVE_ID);
    let refusal = format!("resource \"issue\": {}", "a long refusal ".repeat(20));
    o.vocab.answer_save(Err(FakeTools::api_error(
        400,
        "invalid_vocabulary",
        &refusal,
    )));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, FIELDS_NOTE_ID), "the refusal is said");
    assert_buttons_inside(cx, &o, 800.);
}

#[gpui_kit::test]
fn a_long_resource_label_is_one_line_in_the_title_and_never_pushes_save_out(
    cx: &mut TestAppContext,
) {
    let o = shell_sized(cx, Connection::Connected, 800.);
    let mut status = github_status();
    for resource in &mut status.resources {
        if resource.kind == "issue" {
            resource.label = "Wide label ".repeat(12);
        }
    }
    let tools_listed = status.tools.clone();
    o.state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![status],
                tools: tools_listed,
            },
            cx,
        )
    });
    frame(cx, o.window);
    click(cx, o.window, TOOL_EDIT_FIELDS_ID);
    o.vocab.answer_vocabulary(Ok(PluginVocabulary {
        overrides: VocabularyOverrides::default(),
        not_honoured: (0..40)
            .map(|n| format!("resource \"gone{n}\": the plugin declares no such resource"))
            .collect(),
        notes: vec![],
    }));
    o.vocab.answer_host_vocabulary(Ok(host_vocabulary()));
    o.tools.answer_values(Ok(ValuesPage {
        values: vec![],
        more: false,
    }));
    frame(cx, o.window);
    assert_buttons_inside(cx, &o, 800.);
    with_window(cx, o.window, |window, _| {
        let title = f32::from(window.find(FIELDS_SHEET_TITLE_ID).bounds().size.height);
        assert!(title < 25., "the title is one line, not {title} px high");
    });
}

#[gpui_kit::test]
fn a_long_refusal_and_state_line_never_push_save_out_at_the_smallest_window(
    cx: &mut TestAppContext,
) {
    // 400 high is the smallest the window can be made: the state line (the
    // catalog's failure) and the note (a refusal) are as long as the app
    // shows a message, and the body takes what they leave.
    let long = format!("resource \"issue\": {}", "a long sentence ".repeat(64));
    let o = sheet_with_a_body(
        cx,
        400.,
        Err(FakeTools::api_error(500, "internal", &long)),
        0,
    );
    assert!(drawn(cx, o.window, FIELDS_STATE_ID));
    assert_buttons_inside(cx, &o, 400.);
    // The stored entry is the last thing in the body: scroll to the end.
    scroll_body(cx, &o, 5000.);
    click(cx, o.window, fields_entry_remove_id(0));
    click(cx, o.window, FIELDS_SAVE_ID);
    o.vocab
        .answer_save(Err(FakeTools::api_error(400, "invalid_vocabulary", &long)));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, FIELDS_NOTE_ID), "the refusal is said");
    assert_buttons_inside(cx, &o, 400.);
}

/// The height of the element `id`.
fn height_of(cx: &mut TestAppContext, o: &Opened, id: &'static str) -> f32 {
    with_window(cx, o.window, |window, _| {
        f32::from(window.find(id).bounds().size.height)
    })
}

/// A daemon sentence of the most characters the app shows (1024), as the
/// state line and the note hold it, in a window `height` high: each box takes
/// `cap` (the window's 12th part, at least 48), says by a mark that the
/// sentence goes on, and leaves Save inside the dialog.
fn long_sentences_in(cx: &mut TestAppContext, height: f32, cap: f32) {
    let long = format!("resource \"issue\": {}", "a long sentence ".repeat(64));
    let o = sheet_with_a_body(
        cx,
        height,
        Err(FakeTools::api_error(500, "internal", &long)),
        0,
    );
    assert!(drawn(cx, o.window, FIELDS_STATE_ID));
    let state = height_of(cx, &o, FIELDS_STATE_BOX_ID);
    assert!(
        (state - cap).abs() < 1.,
        "the state line's box is {state} high, not {cap}"
    );
    assert!(
        drawn(cx, o.window, FIELDS_STATE_MORE_ID),
        "the state line says it goes on"
    );
    assert_buttons_inside(cx, &o, height);
    scroll_body(cx, &o, 5000.);
    click(cx, o.window, fields_entry_remove_id(0));
    click(cx, o.window, FIELDS_SAVE_ID);
    o.vocab
        .answer_save(Err(FakeTools::api_error(400, "invalid_vocabulary", &long)));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, FIELDS_NOTE_ID), "the refusal is said");
    let note = height_of(cx, &o, FIELDS_NOTE_BOX_ID);
    assert!(
        (note - cap).abs() < 1.,
        "the note's box is {note} high, not {cap}"
    );
    assert!(
        drawn(cx, o.window, FIELDS_NOTE_MORE_ID),
        "the refusal says it goes on"
    );
    assert_buttons_inside(cx, &o, height);
}

#[gpui_kit::test]
fn a_long_sentence_has_the_smallest_room_and_a_mark_at_400_high(cx: &mut TestAppContext) {
    long_sentences_in(cx, 400., 48.);
}

#[gpui_kit::test]
fn a_long_sentence_has_more_room_in_a_taller_window_and_a_mark(cx: &mut TestAppContext) {
    long_sentences_in(cx, 800., 96.);
}

#[gpui_kit::test]
fn a_sentence_that_fits_has_no_mark(cx: &mut TestAppContext) {
    let o = sheet_with_a_body(
        cx,
        800.,
        Err(FakeTools::api_error(500, "internal", "internal error")),
        0,
    );
    assert!(drawn(cx, o.window, FIELDS_STATE_ID));
    assert!(
        !drawn(cx, o.window, FIELDS_STATE_MORE_ID),
        "a short sentence goes on nowhere"
    );
}

/// Whether the state line says it goes on, for a sentence of `chars`
/// characters in a window `height` high.
fn marked_at(cx: &mut TestAppContext, height: f32, chars: usize) -> bool {
    let sentence = "x".repeat(chars);
    let o = sheet_with_a_body(
        cx,
        height,
        Err(FakeTools::api_error(500, "internal", &sentence)),
        0,
    );
    assert!(drawn(cx, o.window, FIELDS_STATE_ID));
    drawn(cx, o.window, FIELDS_STATE_MORE_ID)
}

#[gpui_kit::test]
fn the_mark_comes_after_the_last_character_a_small_box_is_taken_to_show(cx: &mut TestAppContext) {
    // 400 high: a box of 48, two lines, taken to hold 100 characters.
    assert!(!marked_at(cx, 400., 100), "100 characters fit two lines");
    assert!(marked_at(cx, 400., 101), "101 characters may not");
}

#[gpui_kit::test]
fn the_mark_comes_after_the_last_character_the_tallest_box_is_taken_to_show(
    cx: &mut TestAppContext,
) {
    // 1000 high: a box of 120, six lines, taken to hold 300 characters.
    assert!(!marked_at(cx, 1000., 300), "300 characters fit six lines");
    assert!(marked_at(cx, 1000., 301), "301 characters may not");
}

#[gpui_kit::test]
fn a_window_shorter_than_the_sheet_s_old_minimum_keeps_the_buttons_inside(cx: &mut TestAppContext) {
    // 300 high leaves the sheet 206: it takes that, not a minimum of its own.
    let o = sheet_with_a_body(cx, 300., Ok(host_vocabulary()), 40);
    assert_buttons_inside(cx, &o, 300.);
}

#[gpui_kit::test]
fn a_catalog_that_stalls_past_the_bound_leaves_removals(cx: &mut TestAppContext) {
    let stored = overrides(
        json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]}),
    );
    let o = sheet_asked(cx);
    o.vocab.answer_vocabulary(Ok(PluginVocabulary {
        overrides: stored.clone(),
        not_honoured: vec![],
        notes: vec![],
    }));
    o.tools.answer_values(Ok(ValuesPage {
        values: vec!["open".into(), "triaged".into()],
        more: false,
    }));
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_secs(1)); // the catalog never answers
    frame(cx, o.window);
    assert_eq!(
        label_of(cx, o.window, FIELDS_STATE_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert!(!drawn(cx, o.window, FIELDS_WORDS_ID));
    assert!(!drawn(cx, o.window, fields_add_id()), "no Add a field");
    assert_eq!(
        label_of(cx, o.window, fields_role_id("labels")),
        None,
        "no role offered"
    );
    assert_eq!(
        label_of(cx, o.window, fields_category_id(3)),
        None,
        "no category offered for `triaged`"
    );
    click(cx, o.window, fields_entry_remove_id(0));
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(
        o.vocab
            .saves()
            .pop()
            .map(|(_, expected, sent)| (expected, sent)),
        Some((stored, VocabularyOverrides::default()))
    );
}

#[gpui_kit::test]
fn the_entries_can_be_removed_while_the_roles_are_still_read(cx: &mut TestAppContext) {
    // The catalog stalls (one plugin's command check): the overrides alone let a person remove.
    let stored = overrides(
        json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]}),
    );
    let o = sheet_asked(cx);
    o.vocab.answer_vocabulary(Ok(PluginVocabulary {
        overrides: stored.clone(),
        not_honoured: vec![],
        notes: vec![],
    }));
    o.tools.answer_values(Ok(ValuesPage {
        values: vec!["open".into(), "triaged".into()],
        more: false,
    }));
    frame(cx, o.window);
    assert_eq!(
        label_of(cx, o.window, FIELDS_WORDS_ID).as_deref(),
        Some(WORDS_READING_TEXT)
    );
    assert!(!drawn(cx, o.window, fields_add_id()), "no Add a field");
    assert_eq!(
        label_of(cx, o.window, fields_role_id("labels")),
        None,
        "no menu, no text without the catalog"
    );
    assert_eq!(
        label_of(cx, o.window, fields_category_id(3)),
        None,
        "no category offered for `triaged`"
    );
    assert_eq!(
        label_of(cx, o.window, fields_role_id("status")).as_deref(),
        Some("status"),
        "a role given is text"
    );
    click(cx, o.window, fields_entry_remove_id(0));
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(
        o.vocab
            .saves()
            .pop()
            .map(|(_, expected, sent)| (expected, sent)),
        Some((stored, VocabularyOverrides::default()))
    );
}

#[gpui_kit::test]
fn a_field_s_type_is_drawn_clean(cx: &mut TestAppContext) {
    // The model's type is the plugin's own word: the row cleans it.
    let o = shell_with_issues(cx, Connection::Connected);
    let mut status = github_status();
    for resource in &mut status.resources {
        for field in &mut resource.fields {
            if field.key == "author" {
                field.ty = "te\u{202e}xt\nbox".into();
            }
        }
    }
    let tools_listed = status.tools.clone();
    o.state.update(cx, |state, cx| {
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![status],
                tools: tools_listed,
            },
            cx,
        )
    });
    frame(cx, o.window);
    click(cx, o.window, TOOL_EDIT_FIELDS_ID);
    o.vocab.answer_vocabulary(Ok(PluginVocabulary::default()));
    o.vocab.answer_host_vocabulary(Ok(host_vocabulary()));
    o.tools.answer_values(Ok(ValuesPage {
        values: vec![],
        more: false,
    }));
    frame(cx, o.window);
    let row = label_of(cx, o.window, fields_row_id("author")).unwrap_or_default();
    assert!(
        row.starts_with("Author: author · te xt box"),
        "the row names the type as one clean line: {row}"
    );
}

#[gpui_kit::test]
fn edit_fields_is_drawn_only_while_it_can_open(cx: &mut TestAppContext) {
    let o = shell_with_issues(cx, Connection::Connecting);
    assert!(!drawn(cx, o.window, TOOL_EDIT_FIELDS_ID));
    connect(cx, &o);
    assert!(drawn(cx, o.window, TOOL_EDIT_FIELDS_ID));
    assert!(
        x_of(cx, o.window, TOOL_EDIT_FIELDS_ID) < x_of(cx, o.window, TOOL_CLOSE_ID),
        "before Close"
    );
    assert!(
        !drawn(cx, o.window, TOOL_ACTIONS_ID),
        "the toolbar row stays away"
    );
    let mut status = github_status();
    status.resources.retain(|r| r.kind != "issue");
    let tools = status.tools.clone();
    o.state.update(cx, |s, cx| {
        s.dispatch(
            Action::PluginsLoaded {
                plugins: vec![status],
                tools,
            },
            cx,
        )
    });
    frame(cx, o.window);
    assert!(
        !drawn(cx, o.window, TOOL_EDIT_FIELDS_ID),
        "the view's resource is gone"
    );
}
