//! The form that asks for typed inputs ([`InputForm`]), one control for each
//! field of [`crate::form_vm`]: its label above it and its problem under it.
//!
//! - `Text`, `Number`, `Datetime`, `Link` and `Tags` are a single-line box;
//!   `Multiline` is a box that grows with its text; `Bool` is a checkbox
//!   named by its label; `Choice` is a menu button that shows the chosen
//!   label (`Choose…` with none) and, when the field is optional, lists
//!   `None` first.
//! - A `Record` field is such a button whose choices are the first page of
//!   its resource's records, read once when the form is made and at most
//!   the command timeout: `Loading…` while it reads; the reason and `Try
//!   again` when it fails (the button then offers nothing, never an empty
//!   list that looks like no choices); a line when the page has more. A
//!   record's id is what is sent and its title what is shown.
//! - A field of a type the app does not know has no control, says so, and
//!   keeps the form from being sent ([`InputForm::can_submit`]).
//!
//! A form may start from entries ([`InputForm::with_entries`]), tell what its
//! boxes hold whether valid or not ([`InputForm::entries`]) and carry a line
//! of help under a field ([`InputForm::set_help`]).
//!
//! The entities behind the boxes are made in [`InputForm::new`], never in a
//! render. What a person typed is read only by [`InputForm::values`]; the
//! form logs nothing of a key's value, a label or a choice.

use std::collections::HashMap;

use gpui_kit::component::button::Button;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, ElementId, Entity, FocusHandle, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window,
};
use smithagents_client::PluginItemsParams;
use smithagents_core::plugin::ItemsPage;

use crate::form_vm::{
    empty_entry, form_values, record_choices, unknown_text, Choice, Entry, FieldKind, FormField,
    Problem, CHOICES_CUT_TEXT, CHOICES_UNREAD_TEXT, CHOOSE_LABEL, NO_CHOICE_LABEL,
    RECORD_CHOICES_LIMIT,
};
use crate::link::LinkError;
use crate::model::Connection;
use crate::shell_state::ShellServices;
use crate::table_vm::{LOADING_TEXT, TRY_AGAIN_LABEL};
use crate::theme_adapter::token_paint;
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::answered;

/// Fewest and most lines a growing box shows.
const AREA_MIN_ROWS: usize = 2;
const AREA_MAX_ROWS: usize = 8;

const FORM_ID: &str = "input-form";

/// Element id of the control of the field `key`: its box, checkbox or menu
/// button, named by the field's label.
pub fn form_control_id(key: &str) -> ElementId {
    ElementId::Name(format!("form-control-{key}").into())
}

/// Element id of entry `index` of the menu of the field `key`: the entries'
/// places in the menu, `None` first when the field is optional.
pub fn form_choice_id(key: &str, index: usize) -> ElementId {
    ElementId::Name(format!("form-choice-{key}-{index}").into())
}

/// Element id of the line under the field `key` that says what is wrong.
pub fn form_problem_id(key: &str) -> ElementId {
    ElementId::Name(format!("form-problem-{key}").into())
}

/// Element id of a record field's line: its choices load, could not be
/// read, or are cut.
pub fn form_note_id(key: &str) -> ElementId {
    ElementId::Name(format!("form-note-{key}").into())
}

/// Element id of a record field's `Try again`.
pub fn form_retry_id(key: &str) -> ElementId {
    ElementId::Name(format!("form-retry-{key}").into())
}

/// Element id of the help line under the field `key`.
pub fn form_help_id(key: &str) -> ElementId {
    ElementId::Name(format!("form-help-{key}").into())
}

/// The text a box starts with: its entry's, or none for a missing entry or
/// one of another shape.
fn start_text(start: Option<Entry>) -> String {
    match start {
        Some(Entry::Text(text)) => text,
        _ => String::new(),
    }
}

/// What a field holds.
enum Control {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
    Tick(bool),
    /// A choice or a record, by its value.
    Pick(Option<String>),
    /// No control: the type is not known.
    Nothing,
}

/// Where the read of a record field's choices stands.
enum Reading {
    Loading,
    Ready {
        choices: Vec<Choice>,
        cut: bool,
    },
    /// The whole line, reason included.
    Failed(String),
}

struct Slot {
    field: FormField,
    control: Control,
    /// A record field's choices.
    reading: Option<Reading>,
    read: Option<Task<()>>,
}

/// A form of typed inputs.
pub struct InputForm {
    services: ShellServices,
    slots: Vec<Slot>,
    problems: Vec<Problem>,
    /// A line of help under a field, by its key.
    helps: HashMap<String, String>,
    focus: FocusHandle,
    /// One for each box: an edit takes the problem under its field away.
    _edits: Vec<Subscription>,
}

impl InputForm {
    /// The form of `fields`, every box empty, and the read of each record
    /// field's choices started.
    pub fn new(
        services: ShellServices,
        fields: Vec<FormField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_entries(services, fields, Vec::new(), window, cx)
    }

    /// As [`new`](Self::new), with each box starting from `entries`, one for
    /// each field in order. A missing entry, or one of another shape than its
    /// field's, is the field's empty one.
    pub fn with_entries(
        services: ShellServices,
        fields: Vec<FormField>,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut entries = entries.into_iter();
        let slots: Vec<Slot> = fields
            .into_iter()
            .map(|field| {
                let start = entries.next();
                let control = match &field.kind {
                    FieldKind::Multiline => {
                        let text = start_text(start);
                        Control::Area(cx.new(|cx| {
                            let mut area = TextareaState::new(window, cx)
                                .auto_grow(AREA_MIN_ROWS, AREA_MAX_ROWS);
                            if !text.is_empty() {
                                area.set_value(text, window, cx);
                            }
                            area
                        }))
                    }
                    FieldKind::Text
                    | FieldKind::Number
                    | FieldKind::Datetime
                    | FieldKind::Tags
                    | FieldKind::Link => {
                        let text = start_text(start);
                        Control::Line(cx.new(|cx| {
                            let mut input = InputState::new(window, cx);
                            if !text.is_empty() {
                                input.set_value(text, window, cx);
                            }
                            input
                        }))
                    }
                    FieldKind::Bool => Control::Tick(matches!(start, Some(Entry::Bool(true)))),
                    FieldKind::Choice(_) | FieldKind::Record { .. } => Control::Pick(match start {
                        Some(Entry::Choice(chosen)) => chosen,
                        _ => None,
                    }),
                    FieldKind::Unknown(_) => Control::Nothing,
                };
                let record = matches!(field.kind, FieldKind::Record { .. });
                Slot {
                    field,
                    control,
                    reading: record.then_some(Reading::Loading),
                    read: None,
                }
            })
            .collect();
        let mut edits = Vec::new();
        for slot in &slots {
            let key = slot.field.key.clone();
            match &slot.control {
                Control::Line(input) => {
                    edits.push(cx.subscribe(input, move |this, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            this.edited(&key, cx);
                        }
                    }))
                }
                Control::Area(area) => {
                    edits.push(cx.subscribe(area, move |this, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            this.edited(&key, cx);
                        }
                    }))
                }
                _ => {}
            }
        }
        let mut form = Self {
            services,
            slots,
            problems: Vec::new(),
            helps: HashMap::new(),
            focus: cx.focus_handle(),
            _edits: edits,
        };
        for index in 0..form.slots.len() {
            form.read_choices(index, cx);
        }
        form
    }

    /// The values to send, or every problem, as [`form_values`] judges what
    /// the controls hold.
    ///
    /// # Errors
    ///
    /// Every problem, in the fields' order, when a box holds what its field
    /// does not take or a required one is empty.
    pub fn values(&self, cx: &App) -> Result<serde_json::Value, Vec<Problem>> {
        let fields: Vec<FormField> = self.slots.iter().map(|slot| slot.field.clone()).collect();
        form_values(&fields, &self.entries(cx))
    }

    /// What the boxes hold now, valid or not, in the fields' order: what a
    /// change of the form carries over ([`values`](Self::values) checks the
    /// text and gives nothing for an invalid one).
    pub fn entries(&self, cx: &App) -> Vec<Entry> {
        self.slots
            .iter()
            .map(|slot| match &slot.control {
                Control::Line(input) => Entry::Text(input.read(cx).value().to_string()),
                Control::Area(area) => Entry::Text(area.read(cx).value().to_string()),
                Control::Tick(ticked) => Entry::Bool(*ticked),
                Control::Pick(chosen) => Entry::Choice(chosen.clone()),
                Control::Nothing => empty_entry(&slot.field.kind),
            })
            .collect()
    }

    /// Puts `text` under the field `key`, in small type, as help.
    pub fn set_help(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        self.helps.insert(key.to_owned(), text.to_owned());
        cx.notify();
    }

    /// Draws `problems` under their fields, in place of any shown before;
    /// none takes them all away.
    pub fn show_problems(&mut self, problems: Vec<Problem>, cx: &mut Context<Self>) {
        self.problems = problems;
        cx.notify();
    }

    /// Whether the form can be sent at all: no field is of a type the app
    /// does not know.
    pub fn can_submit(&self) -> bool {
        self.slots
            .iter()
            .all(|slot| !matches!(slot.field.kind, FieldKind::Unknown(_)))
    }

    /// Gives the focus to the first box, or to the form when it has none.
    pub fn focus_first(&self, window: &mut Window, cx: &mut App) {
        let first = self.slots.iter().find_map(|slot| match &slot.control {
            Control::Line(input) => Some(input.clone().into_any()),
            Control::Area(area) => Some(area.clone().into_any()),
            _ => None,
        });
        match first {
            Some(entity) => {
                if let Ok(input) = entity.clone().downcast::<InputState>() {
                    input.update(cx, |input, cx| input.focus(window, cx));
                } else if let Ok(area) = entity.downcast::<TextareaState>() {
                    area.update(cx, |area, cx| area.focus(window, cx));
                }
            }
            None => self.focus.focus(window, cx),
        }
    }

    /// Reads the first page of the records the field `index` lists, once;
    /// again for `Try again`. Does nothing for another kind of field.
    fn read_choices(&mut self, index: usize, cx: &mut Context<Self>) {
        let FieldKind::Record { plugin, resource } = &self.slots[index].field.kind else {
            return;
        };
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            let connected = conn.connection() == Connection::Connected;
            (
                conn.tool_commands().filter(|_| connected).map(|commands| {
                    commands.plugin_items(
                        plugin,
                        resource,
                        PluginItemsParams {
                            limit: Some(RECORD_CHOICES_LIMIT),
                            sort: Some("title".into()),
                            ..Default::default()
                        },
                    )
                }),
                conn.command_timeout(),
            )
        };
        let slot = &mut self.slots[index];
        let Some(command) = command else {
            slot.reading = Some(Reading::Failed(format!(
                "{CHOICES_UNREAD_TEXT}{NOT_CONNECTED_TEXT}"
            )));
            cx.notify();
            return;
        };
        let timer = cx.background_executor().timer(timeout);
        tracing::debug!("reading the choices of a record field");
        slot.reading = Some(Reading::Loading);
        slot.read = Some(cx.spawn(async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| this.choices_read(index, answer, cx));
        }));
        cx.notify();
    }

    /// The read of the field `index` is over, with `answer` (`None` when none
    /// came in time).
    fn choices_read(
        &mut self,
        index: usize,
        answer: Option<Result<ItemsPage, LinkError>>,
        cx: &mut Context<Self>,
    ) {
        let slot = &mut self.slots[index];
        slot.read = None;
        slot.reading = Some(match answer {
            Some(Ok(page)) => {
                tracing::debug!(
                    count = page.items.len(),
                    "the choices of a record field were read"
                );
                Reading::Ready {
                    choices: record_choices(&page),
                    cut: page.next.is_some(),
                }
            }
            Some(Err(error)) => {
                tracing::warn!("the choices of a record field could not be read");
                let reason = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
                Reading::Failed(format!("{CHOICES_UNREAD_TEXT}{reason}"))
            }
            None => {
                tracing::warn!("the daemon did not answer a read of a record field's choices");
                Reading::Failed(format!("{CHOICES_UNREAD_TEXT}{DAEMON_SILENT_TEXT}"))
            }
        });
        cx.notify();
    }

    /// The field `key` was edited: the problem shown under it, if any, is
    /// taken away (the others stay until their fields are edited).
    fn edited(&mut self, key: &str, cx: &mut Context<Self>) {
        let before = self.problems.len();
        self.problems.retain(|problem| problem.key != key);
        if self.problems.len() != before {
            cx.notify();
        }
    }

    fn tick(&mut self, index: usize, ticked: bool, cx: &mut Context<Self>) {
        let key = self.slots.get(index).map(|slot| slot.field.key.clone());
        if let Some(Control::Tick(held)) = self.slots.get_mut(index).map(|slot| &mut slot.control) {
            *held = ticked;
            cx.notify();
        }
        if let Some(key) = key {
            self.edited(&key, cx);
        }
    }

    fn choose(&mut self, index: usize, value: Option<String>, cx: &mut Context<Self>) {
        let key = self.slots.get(index).map(|slot| slot.field.key.clone());
        if let Some(Control::Pick(held)) = self.slots.get_mut(index).map(|slot| &mut slot.control) {
            *held = value;
            cx.notify();
        }
        if let Some(key) = key {
            self.edited(&key, cx);
        }
    }
}

/// A menu entry that reads `text`: a named node, as the menus of the
/// settings are.
pub(crate) fn menu_entry(id: ElementId, text: String) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        div()
            .id(id.clone())
            .role(Role::Group)
            .test_support()
            .aria_label(text.clone())
            .text_sm()
            .child(text.clone())
    })
}

/// The menu of the field `index`: `None` first when it is optional, then
/// `choices`, the one `chosen` checked.
fn choice_menu(
    mut menu: PopupMenu,
    key: &str,
    index: usize,
    optional: bool,
    choices: &[Choice],
    chosen: &Option<String>,
    form: &WeakEntity<InputForm>,
) -> PopupMenu {
    let entries = optional
        .then(|| (NO_CHOICE_LABEL.to_owned(), None))
        .into_iter()
        .chain(
            choices
                .iter()
                .map(|choice| (choice.label.clone(), Some(choice.value.clone()))),
        );
    for (place, (label, value)) in entries.enumerate() {
        let form = form.clone();
        let checked = *chosen == value;
        menu = menu.item(
            menu_entry(form_choice_id(key, place), label)
                .checked(checked)
                .on_click(move |_, _, cx| {
                    let value = value.clone();
                    let _ = form.update(cx, |form, cx| form.choose(index, value, cx));
                }),
        );
    }
    menu
}

/// A line of small type that reads `text`, a status named by it.
fn status_line(id: ElementId, text: String, color: Hsla) -> impl IntoElement {
    let text = SharedString::from(text);
    div()
        .id(id)
        .role(Role::Status)
        .test_support()
        .aria_label(text.clone())
        .flex_1()
        .min_w_0()
        .text_xs()
        .text_color(color)
        .child(text)
}

impl InputForm {
    /// One field: its label above its control, then its note and its problem.
    fn field(
        &self,
        index: usize,
        slot: &Slot,
        muted: Hsla,
        destructive: Hsla,
        form: &WeakEntity<InputForm>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let key = slot.field.key.as_str();
        let label = SharedString::from(slot.field.label.clone());
        let id = form_control_id(key);
        let caption = div()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .child(label.clone());
        let (caption, control): (Option<_>, Option<AnyElement>) = match &slot.control {
            Control::Line(input) => (
                Some(caption),
                Some(
                    Input::new(input)
                        .id(id)
                        .aria_label(label)
                        .small()
                        .into_any_element(),
                ),
            ),
            Control::Area(area) => (
                Some(caption),
                Some(
                    div()
                        .id(id)
                        .role(Role::Group)
                        .test_support()
                        .aria_label(label.clone())
                        .w_full()
                        .child(Textarea::new(area).aria_label(label).small())
                        .into_any_element(),
                ),
            ),
            Control::Tick(ticked) => (
                None,
                Some(
                    Checkbox::new(id)
                        .label(label)
                        .small()
                        .checked(*ticked)
                        .on_click(cx.listener(move |this, ticked: &bool, _, cx| {
                            this.tick(index, *ticked, cx)
                        }))
                        .into_any_element(),
                ),
            ),
            Control::Pick(chosen) => {
                let (choices, usable): (&[Choice], bool) = match (&slot.field.kind, &slot.reading) {
                    (FieldKind::Choice(choices), _) => (choices, true),
                    (_, Some(Reading::Ready { choices, .. })) => (choices, true),
                    _ => (&[], false),
                };
                let shown = chosen
                    .as_ref()
                    .and_then(|value| choices.iter().find(|choice| choice.value == *value))
                    .map_or(CHOOSE_LABEL.to_owned(), |choice| choice.label.clone());
                let (key_owned, optional, choices_owned, chosen_owned) = (
                    key.to_owned(),
                    !slot.field.required,
                    choices.to_vec(),
                    chosen.clone(),
                );
                let form = form.clone();
                (
                    Some(caption),
                    Some(
                        div()
                            .child(crate::views::overlay::dropdown_menu(
                                Button::new(id)
                                    .label(shown)
                                    .accessibility_label(label)
                                    .outline()
                                    .small()
                                    .dropdown_caret(true)
                                    .disabled(!usable),
                                move |menu, _, _| {
                                    choice_menu(
                                        menu,
                                        &key_owned,
                                        index,
                                        optional,
                                        &choices_owned,
                                        &chosen_owned,
                                        &form,
                                    )
                                },
                            ))
                            .into_any_element(),
                    ),
                )
            }
            Control::Nothing => (Some(caption), None),
        };
        let note = slot.reading.as_ref().and_then(|reading| match reading {
            Reading::Loading => Some((LOADING_TEXT.to_owned(), false)),
            Reading::Failed(text) => Some((text.clone(), true)),
            Reading::Ready { cut: true, .. } => Some((CHOICES_CUT_TEXT.to_owned(), false)),
            Reading::Ready { .. } => None,
        });
        let problem = match slot.field.kind {
            FieldKind::Unknown(_) => Some(unknown_text(&slot.field.label)),
            _ => self
                .problems
                .iter()
                .find(|problem| problem.key == slot.field.key)
                .map(|problem| problem.text.clone()),
        };
        v_flex()
            .w_full()
            .gap_1p5()
            .children(caption)
            .children(control)
            .when_some(self.helps.get(key).cloned(), |this, text| {
                this.child(status_line(form_help_id(key), text, muted))
            })
            .when_some(note, |this, (text, failed)| {
                this.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(status_line(form_note_id(key), text, muted))
                        .when(failed, |this| {
                            this.child(
                                Button::new(form_retry_id(key))
                                    .label(TRY_AGAIN_LABEL)
                                    .accessibility_label(TRY_AGAIN_LABEL)
                                    .outline()
                                    .small()
                                    .flex_none()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.read_choices(index, cx)
                                    })),
                            )
                        }),
                )
            })
            .when_some(problem, |this, text| {
                this.child(status_line(form_problem_id(key), text, destructive))
            })
    }
}

impl Render for InputForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let muted = token_paint(native, "muted-foreground", cx);
        let destructive = token_paint(native, "destructive", cx);
        let form = cx.entity().downgrade();
        let fields: Vec<AnyElement> = self
            .slots
            .iter()
            .enumerate()
            .map(|(index, slot)| {
                self.field(index, slot, muted, destructive, &form, cx)
                    .into_any_element()
            })
            .collect();
        v_flex()
            .id(FORM_ID)
            .track_focus(&self.focus)
            .w_full()
            .gap_3()
            .children(fields)
    }
}
