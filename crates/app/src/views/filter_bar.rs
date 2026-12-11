//! The filter chips above a tool's table ([`FilterBar`]): one chip per
//! [`ChipVm`] (the view's offered filters, then any other condition in
//! effect), active ones in the foreground and the others in
//! `muted-foreground`, and `Reset filters` while the filter is not the
//! view's preset. A change says the whole new filter
//! ([`FilterBarEvent::Changed`]); the tool's view hands it to its table,
//! which reads its first page again under it. A change the daemon would
//! refuse ([`refused_change`]) is not made, and the bar says why.
//!
//! A chip of values, of records, of `Yes`/`No` or of spans opens a menu, its
//! `Clear` last; a values menu asks the daemon for the field's values each
//! time it opens (once per opening, never while offline, and never on the
//! UI thread), says `Loading…` meanwhile, and drops the answer when the menu
//! has closed or the view is gone. A chip of a text or a range opens the
//! editor line under the chips, whose input takes the focus: `Apply` (or
//! Enter) applies only what [`typed_contains`] or [`typed_range`] read, and
//! the line says why when it cannot read it; Escape closes it and leaves
//! the filter as it is.
//!
//! The chips are one line that scrolls sideways (to the chip the focus
//! reaches, too): with any number of them the bar is that line, and the
//! editor line while it is open, so it never pushes the table out of the
//! bottom pane. A chip is at most [`CHIP_WIDTH`] wide, its text cut with an
//! ellipsis (its name keeps the text, which [`crate::filters_vm`] bounds).
//! A menu lists at most [`MAX_MENU_VALUES`] of the daemon's values (in a
//! menu of values, none over [`MAX_VALUE_CHARS`] characters) and as many
//! declared ones, plus the chosen ones it does not list, and scrolls; each
//! item is one line, cut.
//!
//! **Sort.** At the end of the chips' line, while the view has a sortable
//! column, `Sort` opens a menu as a chip of values does, from the keyboard
//! too ([`sort_entries`]: two entries for each sortable column, at most
//! [`MAX_SORT_COLUMNS`] of them, then the view's own sort; the one in effect
//! checked). It scrolls and is at most [`MENU_WIDTH`] wide, as a filter menu
//! is, and each entry is one line cut with an ellipsis inside it, at every
//! text scale ([`sort_entry_width`]). Its tooltip and name say the sort in
//! effect ([`sort_name`]). A choice sets that sort at once through the
//! table's [`ToolTable::sort_to`], where a click on a header ends too, and
//! the table reads its first page again in it; choosing the entry already in
//! effect asks nothing. The bar is drawn while it has a chip, `Reset
//! filters` or `Sort`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::table::TableState;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Anchor, AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter,
    FocusHandle, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    Role, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Subscription, Task,
    TestSupportExt as _, WeakEntity, Window,
};
use serde_json::{Map, Value};
use smithagents_core::plugin::{FieldInfo, ValuesPage};

use crate::filters_vm::{
    chips, condition_of, differs_from_preset, newer_text, older_text, preset_of, refused_change,
    typed_contains, typed_range, value_choices, with_condition, ChipVm, Condition, Editor, Typed,
    CHOSEN_FULL_TEXT, MAX_CHOSEN, MAX_CONTAINS_CHARS, MAX_MENU_VALUES, MAX_VALUE_CHARS, SPANS,
};
use crate::link::LinkError;
use crate::model::Connection;
use crate::shell_state::ShellServices;
// For the links of the module's doc.
#[cfg(doc)]
use crate::table_vm::MAX_SORT_COLUMNS;
use crate::table_vm::{sort_entries, sort_name, SortChoice, SortEntryVm, LOADING_TEXT, SORT_LABEL};
use crate::theme_adapter::{region_paint, region_token_paint, Region};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS};
use crate::view_models::NOT_CONNECTED_TEXT;
use crate::views::answered;
use crate::views::tool_table::ToolTable;

/// Element id of `Reset filters`, drawn while the filter is not the view's
/// preset.
pub const RESET_FILTERS_ID: &str = "reset-filters";
/// Element id of the editor line under the chips. Not `filter-…`, which
/// names a chip ([`filter_chip_id`]).
pub const FILTER_EDITOR_ID: &str = "filters-editor";
/// Element id of the bar: the chips' line, and the editor line under it.
pub const FILTER_BAR_ID: &str = "filters";
/// Element id of the chips' line, which scrolls sideways.
pub const FILTER_CHIPS_ID: &str = "filters-chips";
/// Element id of a menu's `Clear`.
pub const FILTER_MENU_CLEAR_ID: &str = "filters-menu-clear";
/// Element id of what a menu says under its choices: `Loading…`, `Could not
/// load the values`, `More values are not listed.`, or that the app is not
/// connected.
pub const FILTER_MENU_NOTE_ID: &str = "filters-menu-note";
/// Element id of what a menu of values says while as many values as a
/// condition takes are chosen.
pub const FILTER_MENU_FULL_ID: &str = "filters-menu-full";
/// Element id of why the bar did not make a change (a status): a ninth
/// condition, or a filter too long for the daemon.
pub const FILTER_REFUSED_ID: &str = "filters-refused";
/// Element id of the editor line's input: the text (`Contains…`) or the
/// least bound (`At least`).
pub const FILTER_INPUT_ID: &str = "filters-input";
/// Element id of the editor line's input for the most bound (`At most`).
pub const FILTER_MAX_INPUT_ID: &str = "filters-max-input";
pub const FILTER_APPLY_ID: &str = "filters-apply";
pub const FILTER_EDITOR_CLEAR_ID: &str = "filters-editor-clear";
/// Element id of what the editor line says when it cannot read what was
/// typed (a status).
pub const FILTER_EDITOR_NOTE_ID: &str = "filters-editor-note";

/// The widest a chip is drawn; its text is cut with an ellipsis.
pub const CHIP_WIDTH: f32 = 240.;
/// The widest a menu is drawn; each item is cut with an ellipsis.
const MENU_WIDTH: f32 = 320.;
/// How much narrower than the menu a Sort menu entry is drawn
/// ([`sort_entry_width`]), in rems: the menu's padding and an item's (4 and
/// 8 px a side at 16 px a rem) and an item's check and gap (12 and 4 px), as
/// the kit draws them; all of them grow with the text scale.
const SORT_ENTRY_INSET_REMS: f32 = 2.5;
/// The width of an input on the editor line.
const INPUT_WIDTH: f32 = 180.;

const RESET_LABEL: &str = "Reset filters";
const CLEAR_LABEL: &str = "Clear";
const APPLY_LABEL: &str = "Apply";
const CONTAINS_PLACEHOLDER: &str = "Contains…";
const AT_LEAST_PLACEHOLDER: &str = "At least";
const AT_MOST_PLACEHOLDER: &str = "At most";
const VALUES_FAILED_TEXT: &str = "Could not load the values";
const MORE_VALUES_TEXT: &str = "More values are not listed.";
const ANY_TIME_LABEL: &str = "Any time";

/// `filter-<key>`.
pub fn filter_chip_id(key: &str) -> ElementId {
    ElementId::Name(format!("filter-{key}").into())
}

/// The `ix`th choice of the open menu, in its order.
pub fn filter_item_id(ix: usize) -> ElementId {
    ("filters-item", ix).into()
}

/// Element id of the `Sort` button, at the end of the chips' line. Not
/// `filter-…`, which names a chip.
pub const SORT_BUTTON_ID: &str = "filters-sort";

/// The `ix`th entry of the open Sort menu.
pub fn sort_item_id(ix: usize) -> ElementId {
    ("filters-sort-item", ix).into()
}

/// What the bar tells the tool's view.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterBarEvent {
    /// The table is to list under this filter, from its first page.
    Changed(Map<String, Value>),
}

/// The open editor line.
struct Editing {
    key: String,
    editor: Editor,
    /// The text, or the least bound.
    first: Entity<InputState>,
    /// The most bound, for a range.
    second: Option<Entity<InputState>>,
    /// The texts it opened with, when it opened on the condition in effect:
    /// a cleaned copy of it, which can read as another condition.
    opened: Option<(String, String)>,
    _inputs: Vec<Subscription>,
}

impl Editing {
    /// What its inputs make now.
    fn typed(&self, cx: &App) -> Typed {
        let first = self.first.read(cx).value();
        match &self.second {
            Some(second) => typed_range(&first, &second.read(cx).value()),
            None => typed_contains(&first),
        }
    }

    /// Whether it opened on the condition in effect and its inputs still
    /// hold the texts it opened with.
    fn unchanged(&self, cx: &App) -> bool {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let now = (
            text(&self.first),
            self.second.as_ref().map(text).unwrap_or_default(),
        );
        self.opened.as_ref() == Some(&now)
    }
}

/// The menu open now, and the values it was given.
struct OpenMenu {
    key: String,
    /// Counts the menus opened, so an answer finds its own.
    opening: u64,
    values: Values,
    _ask: Option<Task<()>>,
}

/// What the daemon said of a field's values.
#[derive(Debug, Clone)]
enum Values {
    /// Not asked: not connected, or not a values menu.
    NotAsked,
    Loading,
    Failed,
    Listed {
        values: Vec<String>,
        more: bool,
    },
}

/// One entry of a menu.
#[derive(Debug, Clone)]
enum Entry {
    /// A choice: choosing it sets the chip's key to `condition`.
    Choice {
        text: String,
        checked: bool,
        enabled: bool,
        condition: Option<Condition>,
    },
    /// What the menu says under its choices, under its element id.
    Note(&'static str, String),
}

/// The filter chips of one tool's view, above its table.
pub struct FilterBar {
    services: ShellServices,
    table: Entity<TableState<ToolTable>>,
    /// Each chip's focus by its key, so the focus goes back to it.
    focus: HashMap<String, FocusHandle>,
    /// The focus of `Sort`, which its menu gives back when it closes.
    sort_focus: FocusHandle,
    /// The chip that had the focus at the last render.
    focused: Option<String>,
    scroll: ScrollHandle,
    editing: Option<Editing>,
    /// Why the last change was not made, until one is.
    refused: Option<&'static str>,
    menu: Option<OpenMenu>,
    /// The menu drawn now, as its builder made it, so an answer can fill it.
    popup: Rc<RefCell<Option<WeakEntity<PopupMenu>>>>,
    openings: u64,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FilterBarEvent> for FilterBar {}

impl FilterBar {
    /// The bar of the table `table`, whose view, fields and filter it shows.
    pub(crate) fn new(
        services: ShellServices,
        table: Entity<TableState<ToolTable>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe(&table, |_, _, cx| cx.notify()),
        ];
        Self {
            services,
            table,
            focus: HashMap::new(),
            sort_focus: cx.focus_handle(),
            focused: None,
            scroll: ScrollHandle::new(),
            editing: None,
            refused: None,
            menu: None,
            popup: Rc::new(RefCell::new(None)),
            openings: 0,
            _subscriptions: subscriptions,
        }
    }

    fn filter(&self, cx: &App) -> Map<String, Value> {
        self.table.read(cx).delegate().filter().clone()
    }

    /// The condition in effect on `key`, when it is one this app reads.
    fn condition(&self, key: &str, cx: &App) -> Option<Condition> {
        self.table
            .read(cx)
            .delegate()
            .filter()
            .get(key)
            .and_then(condition_of)
    }

    fn field(&self, key: &str, cx: &App) -> Option<FieldInfo> {
        self.table
            .read(cx)
            .delegate()
            .fields()
            .iter()
            .find(|field| field.key == key)
            .cloned()
    }

    /// Sets `key`'s condition (None: clears it), when that changes the
    /// filter and the daemon would take the new one ([`refused_change`]);
    /// else the bar says why, and this is false.
    fn set(&mut self, key: &str, condition: Option<Condition>, cx: &mut Context<Self>) -> bool {
        let filter = self.filter(cx);
        let next = with_condition(&filter, key, condition);
        if let Some(why) = refused_change(&filter, &next) {
            tracing::debug!("a filter change the daemon would refuse is not made");
            self.refused = Some(why);
            cx.notify();
            return false;
        }
        if self.refused.take().is_some() {
            cx.notify();
        }
        if next != filter {
            cx.emit(FilterBarEvent::Changed(next));
        }
        true
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        let preset = preset_of(self.table.read(cx).delegate().view());
        if self.refused.take().is_some() {
            cx.notify();
        }
        if preset != self.filter(cx) {
            cx.emit(FilterBarEvent::Changed(preset));
        }
    }

    // ---- Sort -------------------------------------------------------------------

    /// The Sort menu's entries as the table lists now: none while the view
    /// has no sortable column.
    fn sort_entries(&self, cx: &App) -> Vec<SortEntryVm> {
        let table = self.table.read(cx).delegate();
        sort_entries(
            table.columns(),
            table.query_sort(),
            &table.view().sort,
            table.fields(),
        )
    }

    /// A Sort menu's choice: the table sorts so at once, as after a click
    /// on a header. The entry already in effect asks nothing.
    fn sort_to(&mut self, choice: SortChoice, window: &mut Window, cx: &mut Context<Self>) {
        let in_effect = self
            .sort_entries(cx)
            .iter()
            .any(|entry| entry.checked && entry.choice == choice);
        if in_effect {
            tracing::debug!("the sort chosen is the one in effect; nothing is read");
            return;
        }
        self.table.update(cx, |table, cx| {
            table.delegate_mut().sort_to(choice, window, cx)
        });
    }

    // ---- Menus ------------------------------------------------------------------

    /// `key`'s menu opened: a values menu asks the daemon for the field's
    /// values, once, when connected.
    fn menu_opened(
        &mut self,
        key: &str,
        editor: Editor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.openings = self.openings.wrapping_add(1);
        let opening = self.openings;
        *self.popup.borrow_mut() = None;
        let mut menu = OpenMenu {
            key: key.to_owned(),
            opening,
            values: Values::NotAsked,
            _ask: None,
        };
        if matches!(editor, Editor::Values | Editor::OneRecord) {
            let (command, timeout) = {
                let conn = self.services.connection.read(cx);
                let table = self.table.read(cx).delegate();
                let connected = conn.connection() == Connection::Connected;
                (
                    conn.tool_commands().filter(|_| connected).map(|commands| {
                        commands.plugin_values(table.plugin(), &table.view().resource, key)
                    }),
                    conn.command_timeout(),
                )
            };
            if let Some(command) = command {
                let timer = cx.background_executor().timer(timeout);
                menu.values = Values::Loading;
                menu._ask = Some(cx.spawn_in(window, async move |bar, cx| {
                    let answer = answered(command, timer).await;
                    let _ = bar.update_in(cx, |bar, window, cx| {
                        bar.values_answered(opening, answer, window, cx)
                    });
                }));
            } else {
                tracing::debug!("not connected: a filter menu asks for no values");
            }
        }
        self.menu = Some(menu);
        cx.notify();
    }

    /// `key`'s menu closed: what it waits for is dropped.
    fn menu_closed(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.menu.as_ref().is_some_and(|menu| menu.key == key) {
            self.menu = None;
            *self.popup.borrow_mut() = None;
            cx.notify();
        }
    }

    /// The daemon's values for opening `opening`, or `None` when the command
    /// timeout passed. An answer for a menu that has closed goes nowhere.
    fn values_answered(
        &mut self,
        opening: u64,
        answer: Option<Result<ValuesPage, LinkError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.menu.as_mut().filter(|menu| menu.opening == opening) else {
            return;
        };
        menu.values = match answer {
            Some(Ok(mut page)) => {
                let more = page.more || page.values.len() > MAX_MENU_VALUES;
                page.values.truncate(MAX_MENU_VALUES);
                Values::Listed {
                    values: page.values,
                    more,
                }
            }
            Some(Err(error)) => {
                tracing::debug!(error = %error.logged(), "a filter menu's values could not be read");
                Values::Failed
            }
            None => {
                tracing::warn!("the daemon did not answer a filter menu's values in time");
                Values::Failed
            }
        };
        let key = menu.key.clone();
        let popup = self.popup.borrow().as_ref().and_then(WeakEntity::upgrade);
        if let (Some(popup), Some(editor)) = (popup, self.chip_editor(&key, cx)) {
            let entries = self.entries(&key, editor, cx);
            let bar = cx.entity().downgrade();
            popup.update(cx, |popup, cx| {
                popup.rebuild(window, cx, |menu, _, _| {
                    fill_menu(menu, entries, &bar, &key)
                });
            });
        }
        cx.notify();
    }

    /// The editor of `key`'s chip now.
    fn chip_editor(&self, key: &str, cx: &App) -> Option<Editor> {
        let table = self.table.read(cx).delegate();
        chips(table.view(), table.fields(), table.filter())
            .into_iter()
            .find(|chip| chip.key == key)
            .map(|chip| chip.editor)
    }

    /// The entries of `key`'s menu as things are now.
    ///
    /// The choice of what is in effect is checked: `Any` and `Any time` only
    /// while no condition is, and none while one this app cannot read is.
    fn entries(&self, key: &str, editor: Editor, cx: &App) -> Vec<Entry> {
        let current = self.condition(key, cx);
        let in_effect = self.table.read(cx).delegate().filter().contains_key(key);
        let choice = |text: &str, condition: Option<Condition>| Entry::Choice {
            text: text.to_owned(),
            checked: match &condition {
                Some(_) => condition == current,
                None => !in_effect,
            },
            enabled: true,
            condition,
        };
        match editor {
            Editor::YesNo => vec![
                choice("Yes", Some(Condition::Bool(true))),
                choice("No", Some(Condition::Bool(false))),
                choice("Any", None),
            ],
            Editor::Spans => {
                let span = |newer: bool, span: &str| {
                    let words = if newer {
                        newer_text(span)
                    } else {
                        older_text(span)
                    }
                    .unwrap_or_default();
                    let condition = Condition::Within {
                        newer_than: newer.then(|| span.to_owned()),
                        older_than: (!newer).then(|| span.to_owned()),
                        after: None,
                        before: None,
                    };
                    choice(&sentence_case(&words), Some(condition))
                };
                let mut entries: Vec<Entry> = SPANS.iter().map(|s| span(true, s)).collect();
                entries.extend(SPANS.iter().map(|s| span(false, s)));
                entries.push(choice(ANY_TIME_LABEL, None));
                entries
            }
            Editor::Values | Editor::OneRecord => self.value_entries(key, editor, current, cx),
            // The editor line's chips open no menu.
            Editor::Contains | Editor::Range => Vec::new(),
        }
    }

    fn value_entries(
        &self,
        key: &str,
        editor: Editor,
        current: Option<Condition>,
        cx: &App,
    ) -> Vec<Entry> {
        let values = self
            .menu
            .as_ref()
            .filter(|menu| menu.key == key)
            .map_or(Values::Loading, |menu| menu.values.clone());
        // A value longer than a condition takes is not offered: choosing it
        // would make a filter the daemon refuses. A record id may be longer.
        let daemon: Vec<String> = match &values {
            Values::Listed { values, .. } => values
                .iter()
                .filter(|value| {
                    editor != Editor::Values || value.chars().count() <= MAX_VALUE_CHARS
                })
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        let mut listed = match self.field(key, cx) {
            Some(field) if editor == Editor::Values => value_choices(&field, &daemon),
            // A record's values have no labels.
            _ => value_choices(&no_field(key), &daemon),
        };
        let chosen: Vec<String> = match current {
            Some(Condition::Values(values)) if editor == Editor::Values => values,
            Some(Condition::Record(id)) if editor == Editor::OneRecord => vec![id],
            _ => Vec::new(),
        };
        // What is chosen can be unchecked even when nothing lists it.
        for value in &chosen {
            if !listed.iter().any(|(_, listed)| listed == value) {
                let label = match shown_text(value, MAX_SHOWN_LABEL_CHARS) {
                    label if label.is_empty() => "\"\"".to_owned(),
                    label => label,
                };
                listed.push((label, value.clone()));
            }
        }
        let full = chosen.len() >= MAX_CHOSEN;
        let mut entries: Vec<Entry> = listed
            .into_iter()
            .map(|(text, value)| {
                let checked = chosen.contains(&value);
                let condition = match editor {
                    Editor::OneRecord => Some(Condition::Record(value)),
                    _ if checked => Some(Condition::Values(
                        chosen.iter().filter(|v| **v != value).cloned().collect(),
                    )),
                    _ => Some(Condition::Values(
                        chosen.iter().cloned().chain(Some(value)).collect(),
                    )),
                };
                Entry::Choice {
                    text,
                    checked,
                    enabled: checked || editor == Editor::OneRecord || !full,
                    condition,
                }
            })
            .collect();
        if full && editor == Editor::Values {
            entries.push(Entry::Note(
                FILTER_MENU_FULL_ID,
                CHOSEN_FULL_TEXT.to_owned(),
            ));
        }
        let note = match values {
            Values::NotAsked => Some(NOT_CONNECTED_TEXT),
            Values::Loading => Some(LOADING_TEXT),
            Values::Failed => Some(VALUES_FAILED_TEXT),
            Values::Listed { more: true, .. } => Some(MORE_VALUES_TEXT),
            Values::Listed { more: false, .. } => None,
        };
        entries.extend(note.map(|note| Entry::Note(FILTER_MENU_NOTE_ID, note.to_owned())));
        entries
    }

    // ---- The editor line --------------------------------------------------------

    /// Opens `key`'s editor line, holding the condition in effect, its
    /// input focused; or closes it when it is open.
    fn toggle_editor(
        &mut self,
        key: &str,
        editor: Editor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .editing
            .as_ref()
            .is_some_and(|editing| editing.key == key)
        {
            self.close_editor(window, cx);
            return;
        }
        let opened = match self.condition(key, cx) {
            // The text in effect may be a preset's, which is the plugin's:
            // any is cleaned as its chip shows it.
            Some(Condition::Contains(text)) if editor == Editor::Contains => {
                Some((shown_text(&text, MAX_CONTAINS_CHARS), String::new()))
            }
            Some(Condition::Range { min, max }) if editor == Editor::Range => {
                let bound = |n: Option<f64>| n.map(|n| n.to_string()).unwrap_or_default();
                Some((bound(min), bound(max)))
            }
            _ => None,
        };
        let (first_text, second_text) = opened.clone().unwrap_or_default();
        let input = |placeholder: &'static str,
                     text: String,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(text)
            })
        };
        let range = editor == Editor::Range;
        let first_placeholder = if range {
            AT_LEAST_PLACEHOLDER
        } else {
            CONTAINS_PLACEHOLDER
        };
        let first = input(first_placeholder, first_text, window, cx);
        let second = range.then(|| input(AT_MOST_PLACEHOLDER, second_text, window, cx));
        let inputs =
            std::iter::once(&first)
                .chain(second.as_ref())
                .map(|input| {
                    cx.subscribe_in(input, window, |bar, _, event: &InputEvent, window, cx| {
                        match event {
                            InputEvent::PressEnter { .. } => bar.apply(window, cx),
                            InputEvent::Change => cx.notify(),
                            InputEvent::Focus | InputEvent::Blur => {}
                        }
                    })
                })
                .collect();
        first.update(cx, |input, cx| input.focus(window, cx));
        self.editing = Some(Editing {
            key: key.to_owned(),
            editor,
            first,
            second,
            opened,
            _inputs: inputs,
        });
        cx.notify();
    }

    /// Closes the editor line, and gives the focus back to its chip.
    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.take() else {
            return;
        };
        if let Some(focus) = self.focus.get(&editing.key) {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    /// `Apply` or Enter: what was typed, once it is read; else nothing
    /// changes and the line says why. Unchanged since it opened on the
    /// condition in effect, it changes nothing and closes.
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &self.editing else {
            return;
        };
        if editing.unchanged(cx) {
            // Its text is a cleaned copy of the condition in effect, which
            // can read as another (a run of spaces as one): that one stays.
            self.refused = None;
            self.close_editor(window, cx);
            return;
        }
        let Typed::Ready(condition) = editing.typed(cx) else {
            cx.notify();
            return;
        };
        let key = editing.key.clone();
        tracing::debug!(editor = ?editing.editor, "a typed filter is applied");
        if self.set(&key, Some(condition), cx) {
            self.close_editor(window, cx);
        }
    }

    fn clear_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.editing.as_ref().map(|editing| editing.key.clone()) else {
            return;
        };
        if self.set(&key, None, cx) {
            self.close_editor(window, cx);
        }
    }
}

/// A field under `key` that declares nothing, for a menu of values as the
/// daemon writes them.
fn no_field(key: &str) -> FieldInfo {
    FieldInfo {
        key: key.to_owned(),
        label: String::new(),
        ty: String::new(),
        role: None,
        sortable: false,
        filterable: false,
        values: Vec::new(),
        to: None,
        parent: false,
    }
}

/// `words` with its first letter in upper case (`Last 7 days`).
fn sentence_case(words: &str) -> String {
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// An entry that reads `text`, on one line, cut. An element item's menu
/// item has no name of its own, so the entry carries a named node in
/// `role`: a choice is a group, a note a status (the arrow keys skip a
/// note, a disabled item, so assistive technology is told it).
fn entry_item(id: ElementId, text: String, role: Role) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| entry_line(id.clone(), text.clone(), role))
}

/// What [`entry_item`] draws: `text`, on one line, cut, named by itself.
fn entry_line(id: ElementId, text: String, role: Role) -> impl IntoElement + Styled {
    div()
        .id(id)
        .role(role)
        .test_support()
        .aria_label(text.clone())
        .min_w_0()
        .text_sm()
        .truncate()
        .child(text)
}

/// `entries`, then `Clear`; choosing one sets `key`'s condition through
/// `bar`.
fn fill_menu(
    mut menu: PopupMenu,
    entries: Vec<Entry>,
    bar: &WeakEntity<FilterBar>,
    key: &str,
) -> PopupMenu {
    menu = menu.scrollable(true).max_w(px(MENU_WIDTH));
    let mut choices = 0;
    for entry in entries {
        match entry {
            Entry::Choice {
                text,
                checked,
                enabled,
                condition,
            } => {
                let (bar, key) = (bar.clone(), key.to_owned());
                menu = menu.item(
                    entry_item(filter_item_id(choices), text, Role::Group)
                        .checked(checked)
                        .disabled(!enabled)
                        .on_click(move |_, _, cx| {
                            let _ = bar.update(cx, |bar, cx| bar.set(&key, condition.clone(), cx));
                        }),
                );
                choices += 1;
            }
            Entry::Note(id, text) => {
                menu = menu.item(entry_item(id.into(), text, Role::Status).disabled(true));
            }
        }
    }
    let (bar, key) = (bar.clone(), key.to_owned());
    menu.separator().item(
        entry_item(
            FILTER_MENU_CLEAR_ID.into(),
            CLEAR_LABEL.to_owned(),
            Role::Group,
        )
        .on_click(move |_, _, cx| {
            let _ = bar.update(cx, |bar, cx| bar.set(&key, None, cx));
        }),
    )
}

/// The widest a Sort menu entry is drawn in `window`, so a long one is cut
/// with an ellipsis inside its item: [`MENU_WIDTH`] less
/// [`SORT_ENTRY_INSET_REMS`] at the window's text scale. The kit's item
/// never shrinks an entry to fit.
fn sort_entry_width(window: &Window) -> Pixels {
    px(MENU_WIDTH) - window.rem_size() * SORT_ENTRY_INSET_REMS
}

/// The Sort menu: `entries`, each one line, cut, named by its text, the
/// one in effect checked; choosing one sets it through `bar`.
fn fill_sort_menu(
    mut menu: PopupMenu,
    entries: Vec<SortEntryVm>,
    bar: &WeakEntity<FilterBar>,
) -> PopupMenu {
    menu = menu.scrollable(true).max_w(px(MENU_WIDTH));
    for (ix, entry) in entries.into_iter().enumerate() {
        let (bar, choice, text) = (bar.clone(), entry.choice, entry.text);
        let line = move |window: &mut Window, _: &mut App| {
            entry_line(sort_item_id(ix), text.clone(), Role::Group).max_w(sort_entry_width(window))
        };
        menu = menu.item(
            PopupMenuItem::element(line)
                .checked(entry.checked)
                .on_click(move |_, window, cx| {
                    let _ = bar.update(cx, |bar, cx| bar.sort_to(choice, window, cx));
                }),
        );
    }
    menu
}

/// The colours the bar is drawn in, from the theme's tokens.
struct Paint {
    foreground: Hsla,
    muted: Hsla,
    destructive: Hsla,
}

impl FilterBar {
    /// One chip: a button that opens its menu or its editor line.
    fn chip(&mut self, chip: ChipVm, paint: &Paint, cx: &mut Context<Self>) -> AnyElement {
        let focus = self
            .focus
            .entry(chip.key.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let text = SharedString::from(chip.text);
        let button = Button::new(filter_chip_id(&chip.key))
            .label(text.clone())
            .accessibility_label(text)
            .outline()
            .small()
            .max_w(px(CHIP_WIDTH))
            .text_color(if chip.active {
                paint.foreground
            } else {
                paint.muted
            })
            .track_focus(&focus);
        let key = chip.key;
        let editor = chip.editor;
        match editor {
            Editor::Contains | Editor::Range => {
                let open = self
                    .editing
                    .as_ref()
                    .is_some_and(|editing| editing.key == key);
                button
                    .aria_expanded(open)
                    .on_click(cx.listener(move |bar, _, window, cx| {
                        bar.toggle_editor(&key, editor, window, cx)
                    }))
                    .into_any_element()
            }
            Editor::Values | Editor::OneRecord | Editor::YesNo | Editor::Spans => {
                let bar = cx.entity().downgrade();
                let popup = self.popup.clone();
                let menu_key = key.clone();
                let opened = cx.entity().downgrade();
                button
                    .dropdown_menu(move |menu, _, cx| {
                        *popup.borrow_mut() = Some(cx.weak_entity());
                        let entries = bar
                            .upgrade()
                            .map(|bar| bar.read(cx).entries(&menu_key, editor, cx))
                            .unwrap_or_default();
                        fill_menu(menu, entries, &bar, &menu_key)
                    })
                    .on_open_change(move |open, window, cx| {
                        crate::views::overlay::set_menu_occluded(*open, window, cx);
                        let _ = opened.update(cx, |bar, cx| {
                            if *open {
                                bar.menu_opened(&key, editor, window, cx)
                            } else {
                                bar.menu_closed(&key, cx)
                            }
                        });
                    })
                    .into_any_element()
            }
        }
    }

    /// `Sort`, named and tipped `name` (the sort in effect), which opens
    /// the Sort menu under its right edge, at the end of the line.
    fn sort_button(&self, name: String, cx: &mut Context<Self>) -> AnyElement {
        let name = SharedString::from(name);
        let bar = cx.entity().downgrade();
        crate::views::overlay::dropdown_menu_with_anchor(
            Button::new(SORT_BUTTON_ID)
                .label(SORT_LABEL)
                .accessibility_label(name.clone())
                .tooltip(name)
                .outline()
                .small()
                .flex_none()
                .track_focus(&self.sort_focus),
            Anchor::TopRight,
            move |menu, _, cx| {
                let entries = bar
                    .upgrade()
                    .map(|bar| bar.read(cx).sort_entries(cx))
                    .unwrap_or_default();
                fill_sort_menu(menu, entries, &bar)
            },
        )
        .into_any_element()
    }

    /// The editor line: its input or inputs, `Apply` while what is typed is
    /// read, `Clear`, and why it is not read.
    fn editor_line(&self, paint: &Paint, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let editing = self.editing.as_ref()?;
        let typed = editing.typed(cx);
        let ready = matches!(typed, Typed::Ready(_));
        let why = match typed {
            Typed::Refused(why) => Some(SharedString::from(why)),
            _ => None,
        };
        let range = editing.editor == Editor::Range;
        let first_name = if range {
            AT_LEAST_PLACEHOLDER
        } else {
            CONTAINS_PLACEHOLDER
        };
        let input = |state: &Entity<InputState>, id: &'static str, name: &'static str| {
            div()
                .flex_none()
                .w(px(INPUT_WIDTH))
                .child(Input::new(state).id(id).aria_label(name).small())
        };
        Some(
            h_flex()
                .id(FILTER_EDITOR_ID)
                .test_support()
                .w_full()
                .gap_2()
                .items_center()
                // The input passes Escape on; it ends here.
                .on_action(cx.listener(|bar, _: &Escape, window, cx| bar.close_editor(window, cx)))
                .child(input(&editing.first, FILTER_INPUT_ID, first_name))
                .when_some(editing.second.as_ref(), |line, second| {
                    line.child(input(second, FILTER_MAX_INPUT_ID, AT_MOST_PLACEHOLDER))
                })
                .child(
                    Button::new(FILTER_APPLY_ID)
                        .label(APPLY_LABEL)
                        .accessibility_label(APPLY_LABEL)
                        .outline()
                        .small()
                        .disabled(!ready)
                        .on_click(cx.listener(|bar, _, window, cx| bar.apply(window, cx))),
                )
                .child(
                    Button::new(FILTER_EDITOR_CLEAR_ID)
                        .label(CLEAR_LABEL)
                        .accessibility_label(CLEAR_LABEL)
                        .ghost()
                        .small()
                        .on_click(cx.listener(|bar, _, window, cx| bar.clear_editor(window, cx))),
                )
                .when_some(why, |line, why| {
                    line.child(
                        div()
                            .id(FILTER_EDITOR_NOTE_ID)
                            .role(Role::Status)
                            .test_support()
                            .aria_label(why.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(paint.destructive)
                            .child(why),
                    )
                }),
        )
    }
}

impl Render for FilterBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (chips_now, reset) = {
            let table = self.table.read(cx).delegate();
            (
                chips(table.view(), table.fields(), table.filter()),
                differs_from_preset(table.view(), table.filter()),
            )
        };
        // `Sort` while its menu has an entry, named by the sort in effect.
        let sort = (!self.sort_entries(cx).is_empty()).then(|| {
            let table = self.table.read(cx).delegate();
            sort_name(table.query_sort(), &table.view().sort, table.fields())
        });
        if chips_now.is_empty() && !reset && sort.is_none() {
            return div().into_any_element();
        }
        let native = self.services.appearance.read(cx).native_theme();
        let (_, foreground) = region_paint(native, Region::RightPane, cx);
        let paint = Paint {
            foreground,
            muted: region_token_paint(native, Region::RightPane, "muted-foreground", cx),
            destructive: region_token_paint(native, Region::RightPane, "destructive", cx),
        };
        // The line scrolls to the chip the focus has just reached.
        let focused = chips_now.iter().position(|chip| {
            self.focus
                .get(&chip.key)
                .is_some_and(|focus| focus.is_focused(window))
        });
        let focused_key = focused.map(|ix| chips_now[ix].key.clone());
        if focused_key != self.focused {
            if let Some(ix) = focused {
                self.scroll.scroll_to_item(ix);
            }
            self.focused = focused_key;
        }
        self.focus
            .retain(|key, _| chips_now.iter().any(|chip| chip.key == *key));
        let chip_elements: Vec<AnyElement> = chips_now
            .into_iter()
            .map(|chip| self.chip(chip, &paint, cx))
            .collect();
        let editor_line = self.editor_line(&paint, cx);
        let refused = self.refused.map(|why| {
            div()
                .id(FILTER_REFUSED_ID)
                .role(Role::Status)
                .test_support()
                .aria_label(why)
                .w_full()
                .truncate()
                .text_xs()
                .text_color(paint.destructive)
                .child(why)
        });
        v_flex()
            .id(FILTER_BAR_ID)
            .test_support()
            .flex_none()
            .w_full()
            .px_3()
            .pb_2()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        h_flex()
                            .id(FILTER_CHIPS_ID)
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .overflow_x_scroll()
                            .track_scroll(&self.scroll)
                            .children(chip_elements),
                    )
                    .when(reset, |line| {
                        line.child(
                            Button::new(RESET_FILTERS_ID)
                                .label(RESET_LABEL)
                                .accessibility_label(RESET_LABEL)
                                .ghost()
                                .small()
                                .flex_none()
                                .on_click(cx.listener(|bar, _, _, cx| bar.reset(cx))),
                        )
                    })
                    .children(sort.map(|name| self.sort_button(name, cx))),
            )
            .children(editor_line)
            .children(refused)
            .into_any_element()
    }
}
