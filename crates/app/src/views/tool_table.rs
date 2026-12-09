//! The table of a plugin's tool ([`ToolTable`], the kit's table delegate):
//! the records of the tool's view as [`crate::table_vm`] reads them, in the
//! view's columns, sorted and paged by the daemon, each record of a view with
//! children expandable to them, and what the table says when it is loading,
//! empty, failed or full ([`note_line`]).
//!
//! Every read the model asks for goes through the shell's tool commands, and
//! the model is given its answer exactly once: the page, the link's error
//! (`bad_cursor` as such), `The daemon did not answer` once the command
//! timeout has passed, or `Not connected to the daemon` when the connection
//! drops while it waits ([`ToolTable::give_up`]). A read whose table is
//! dropped goes with it, and its answer reaches nothing. Offline (no
//! commands at all) nothing is asked, and the table says `Loading…`.
//!
//! A cell is drawn on one line in its column and cut with an ellipsis, and
//! its accessible text is the model's text. A link is drawn as text: nothing
//! in a cell opens anything yet. The kit's table asks only for the cells of
//! the rows in view, and the rows are read from the model's
//! [`rows`](TableModel::rows) again after each change of it, so a row the
//! model collapsed is never drawn open. A table whose model starts over (a
//! sort, a filter, a retry with no rows) goes back to its first row with
//! nothing selected; any other change keeps its place, and its selection on
//! the record (or child row) it showed.
//!
//! A record (or child row) the person selects is the shell's selected
//! record, which the right pane shows; each answer carries a newer copy of
//! it, when the table holds one ([`ToolTable::select`]). A collapse that
//! removes the selected child row (or children note) selects its parent's
//! row instead, as the person's own selection.
//!
//! **One sort path.** A click on a sortable header and a choice in the
//! filter bar's Sort menu both end in [`ToolTable::sort_to`]: the same read
//! of the first page, and the headers read again after it.
//!
//! **The keys.** The table is one tab stop: the kit's table holds the one
//! focus, and the disclosures are no tab stops. Up and Down are the kit's;
//! on the selected row Right and Left move as in a tree
//! ([`ToolTable::right`], [`ToolTable::left`]), and the tool's view carries
//! out what they say. A key reads the daemon only as the pointer would:
//! Down, End and Page Down read the next page as scrolling does; a selection
//! that rests on a record that offers a start reads its match once (the
//! right pane asks it); an expansion reads its children, as the
//! disclosure's click does.
//!
//! **Marks.** While the tool's view is offered an action that takes a
//! selection ([`ToolTable::set_marks_offered`]), the first cell of each record
//! row (never of a child row or a children note) starts with a checkbox
//! ([`mark_id`]). It is no tab stop, and its click neither selects the row nor
//! shows the detail: the keyboard's way is Space on the selected row
//! ([`ToolTable::toggle_mark`]). At most [`MAX_SELECTION`] records are
//! marked. The marks are record ids: they are cleared when the model starts
//! over (a sort, a filter, a retry with no rows), and after any other change
//! a mark whose record the model no longer holds is dropped. A selection
//! never holds a record the person cannot see.

use chrono::{DateTime, Utc};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{h_flex, v_flex, Icon, IconName, Sizable as _, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, Context, Div, ElementId, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, TestSupportExt as _, WeakEntity, Window,
};
use serde_json::{Map, Value};
use smithagents_client::ClientError;
use smithagents_core::plugin::{FieldInfo, ItemsPage, ResourceItem, SortInfo, ToolInfo, ViewInfo};
use smithagents_theme::native::NativeTheme;

use crate::actions_vm::{OfferTarget, MAX_SELECTION, SELECTION_FULL_TEXT};
use crate::link::LinkError;
use crate::plugins_model::PluginsModel;
use crate::shell_state::{AppearanceState, ConnectionState, PluginsState, ShellServices};
use crate::table_vm::{
    cell, child_cell, columns, Cell, ColumnVm, Fetch, FetchFailure, FetchTarget, RowRef,
    SortChoice, TableModel, LOADING_TEXT, TRY_AGAIN_LABEL,
};
use crate::theme_adapter::{region_paint, token_paint, Region};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS};
use crate::view_models::{command_error_text, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::action_start::notify_text;
use crate::views::answered;

/// Element id of the frame the table is drawn in.
pub const TOOL_TABLE_ID: &str = "tool-table";
/// Element id of what the table says (a status): loading, empty, failed or
/// full. With no rows it is drawn in the table's place, else under it.
pub const TOOL_NOTE_ID: &str = "tool-note";
/// Element id of the `Try again` button, drawn beside the note after a
/// failed read.
pub const TOOL_TRY_AGAIN_ID: &str = "tool-try-again";
/// Element id of a number in its cell, drawn on the cell's right.
pub const TOOL_FIGURE_ID: &str = "tool-figure";
const DISCLOSURE_ID: &str = "tool-disclosure";
const MARK_ID: &str = "tool-mark";
/// The first word of a disclosure's name, by what its click does.
const EXPAND_LABEL: &str = "Expand";
const COLLAPSE_LABEL: &str = "Collapse";
/// The first word of a mark's name.
const SELECT_LABEL: &str = "Select";

/// The disclosure of record row `row`: the record at that index of the
/// model's records, whatever rows of children are drawn above it.
pub fn disclosure_id(row: usize) -> ElementId {
    (DISCLOSURE_ID, row).into()
}

/// The mark (checkbox) of the record at index `record` of the model's
/// records, counted as [`disclosure_id`] counts.
pub fn mark_id(record: usize) -> ElementId {
    (MARK_ID, record).into()
}

/// What a mark's toggle did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkOutcome {
    Marked,
    Unmarked,
    /// [`MAX_SELECTION`] records are marked already: nothing changed.
    Full,
    /// The row is no record row, or no marks are offered: nothing changed.
    NotARecord,
}

/// The width a column starts at: the title's wider than the others (the
/// kit's own width).
const TITLE_WIDTH: f32 = 240.;
const COLUMN_WIDTH: f32 = 100.;
/// The widest a chip of tags is drawn; its text is cut with an ellipsis.
const CHIP_WIDTH: f32 = 160.;

/// What a `Try again` click does.
pub(crate) type Retry = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One read sent and not yet answered.
struct InFlight {
    /// Counts the reads the table sent, so an answer finds its own.
    read: u64,
    fetch: Fetch,
    _task: Task<()>,
}

/// The records of one tool's view, for the kit's table. One per tool view,
/// which is kept by the tool's full id; nothing here is keyed by a view id.
pub struct ToolTable {
    plugins: WeakEntity<PluginsState>,
    connection: WeakEntity<ConnectionState>,
    appearance: WeakEntity<AppearanceState>,
    plugin: String,
    /// The tool's view as the table was built from it, and its resources'
    /// fields as the table holds them; a view that changes gets a new table;
    /// new fields are taken in place.
    view: ViewInfo,
    fields: Vec<FieldInfo>,
    child_fields: Vec<FieldInfo>,
    columns: Vec<ColumnVm>,
    child_columns: Vec<ColumnVm>,
    model: TableModel,
    /// The generation of the model's query as of its last change: a read of
    /// another one means the model started over.
    generation: u64,
    /// What the kit's selected row shows, so that the selection stays on it
    /// while rows come and go above it.
    selected: Option<RowKey>,
    /// The row the table itself put the kit's selection back on, after its
    /// rows moved, until the kit says so: that is no selection of the
    /// person's.
    following: Option<usize>,
    /// The model was given an answer to a read of its rows: from then on a
    /// read of the first page (after a sort, say) says `Loading…` under the
    /// headers, so their sort buttons stay, and not in the table's place.
    rows_answered: bool,
    /// The model's rows as of its last change.
    rows: Vec<RowRef>,
    /// The widths of the columns, kept when the columns are read again.
    widths: Vec<Option<Pixels>>,
    in_flight: Vec<InFlight>,
    /// Reads that had no tool commands to be sent through (no link yet): the
    /// newest of each target, sent when the commands come
    /// ([`Self::send_unsent`]).
    unsent: Vec<Fetch>,
    reads: u64,
    /// The first cell of each record row has a mark.
    marks_offered: bool,
    /// The ids of the records marked.
    marks: Vec<String>,
}

/// A drawn row by what it shows, which a change of the rows does not move.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RowKey {
    Record(String),
    Child { parent: String, child: String },
    ChildNote(String),
}

/// What Right or Left on the selected row does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyMove {
    Nothing,
    /// The row expanded or collapsed; the selection stays.
    Toggled,
    /// The selection moves to this drawn row.
    Select(usize),
}

/// The fields of `kind` as the model holds them; none while not known.
fn resource_fields<'m>(plugins: &'m PluginsModel, plugin: &str, kind: &str) -> &'m [FieldInfo] {
    plugins
        .resource(plugin, kind)
        .map_or(&[], |resource| resource.fields.as_slice())
}

/// Whether `fields` holds the field `key` and it can be filtered on.
fn filterable(fields: &[FieldInfo], key: &str) -> bool {
    fields
        .iter()
        .any(|field| field.key == key && field.filterable)
}

/// The view of a tool the model does not list: no columns, nothing to read.
fn unlisted_view() -> ViewInfo {
    ViewInfo {
        id: String::new(),
        resource: String::new(),
        columns: Vec::new(),
        sort: SortInfo {
            by: "updated_at".into(),
            dir: "desc".into(),
        },
        filters: Vec::new(),
        filter: None,
        children: None,
    }
}

/// How the model is told why a read has no page.
fn failure(error: &LinkError) -> FetchFailure {
    match error {
        LinkError::Client(ClientError::Api { code, .. }) if code == "bad_cursor" => {
            FetchFailure::BadCursor
        }
        other => FetchFailure::Other(command_error_text(other)),
    }
}

impl ToolTable {
    /// The table of the tool `tool_id` as the model lists it, and the first
    /// read to send. A tool the model does not list gets a table that reads
    /// nothing (the panes draw no view for it, and drop it).
    pub(crate) fn new(services: &ShellServices, tool_id: &str, cx: &App) -> (Self, Option<Fetch>) {
        let plugins = services.plugins.read(cx).plugins();
        let tool = plugins.tool(tool_id);
        let plugin = tool.map_or_else(String::new, |tool| tool.plugin_id.clone());
        let view = tool.map_or_else(unlisted_view, |tool| tool.view.clone());
        let fields = resource_fields(plugins, &plugin, &view.resource).to_vec();
        let (child_fields, child_columns) = match &view.children {
            Some(children) => {
                let fields = resource_fields(plugins, &plugin, &children.resource).to_vec();
                let child_columns = columns(&children.columns, &fields);
                (fields, child_columns)
            }
            None => (Vec::new(), Vec::new()),
        };
        let (model, first) = TableModel::new(&view);
        let table = ToolTable {
            plugins: services.plugins.downgrade(),
            connection: services.connection.downgrade(),
            appearance: services.appearance.downgrade(),
            columns: columns(&view.columns, &fields),
            widths: Vec::new(),
            rows: model.rows(),
            plugin,
            view,
            fields,
            child_fields,
            child_columns,
            generation: first.generation,
            selected: None,
            following: None,
            model,
            rows_answered: false,
            in_flight: Vec::new(),
            unsent: Vec::new(),
            reads: 0,
            marks_offered: false,
            marks: Vec::new(),
        };
        (table, tool.is_some().then_some(first))
    }

    /// Whether the table was built from `tool`'s plugin and view. Its
    /// resources' fields are not compared: new ones are taken in place
    /// ([`Self::take_fields`]).
    pub(crate) fn built_for(&self, tool: &ToolInfo) -> bool {
        self.plugin == tool.plugin_id && self.view == tool.view
    }

    /// The fields of the view's resource and of its children's as `plugins`
    /// holds them, when either list differs from the table's; `None` when
    /// both are the same.
    pub(crate) fn new_fields(
        &self,
        plugins: &PluginsModel,
    ) -> Option<(Vec<FieldInfo>, Vec<FieldInfo>)> {
        let fields = resource_fields(plugins, &self.plugin, &self.view.resource);
        let child_fields = match &self.view.children {
            Some(children) => resource_fields(plugins, &self.plugin, &children.resource),
            None => &[],
        };
        (self.fields != fields || self.child_fields != child_fields)
            .then(|| (fields.to_vec(), child_fields.to_vec()))
    }

    /// Takes `fields` and `child_fields` in place. The columns are made again
    /// from the view's own (the same count, so the widths stay), and the
    /// selection, the marks and the sort stay. A key of the filter that named
    /// a filterable field and now names none is dropped, and the table then
    /// lists from its first page under what is left, which clears the
    /// selection and the marks as a person's change of the chips does;
    /// otherwise it reads its rows and its expanded rows again.
    pub(crate) fn take_fields(
        &mut self,
        fields: Vec<FieldInfo>,
        child_fields: Vec<FieldInfo>,
        cx: &mut Context<TableState<Self>>,
    ) {
        let gone: Vec<String> = self
            .filter()
            .keys()
            .filter(|key| filterable(&self.fields, key) && !filterable(&fields, key))
            .cloned()
            .collect();
        tracing::debug!("the table took its resource's new fields");
        // A read held for the old fields is answered, not sent after the take.
        self.answer_held(cx);
        self.columns = columns(&self.view.columns, &fields);
        self.child_columns = self
            .view
            .children
            .as_ref()
            .map_or_else(Vec::new, |children| {
                columns(&children.columns, &child_fields)
            });
        self.fields = fields;
        self.child_fields = child_fields;
        // The kit's table reads the headers again once it is free.
        let table = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = table.update(cx, refresh_columns);
        });
        if gone.is_empty() {
            self.changed(true, true, cx);
            return;
        }
        tracing::debug!(
            dropped = gone.len(),
            "the table's filter lost a field that is no longer filterable"
        );
        let mut filter = self.filter().clone();
        for key in &gone {
            filter.remove(key);
        }
        self.set_filter(filter, cx);
    }

    /// The data revisions of the view's resource and of its children's (0
    /// without children).
    pub(crate) fn revisions(&self, plugins: &PluginsModel) -> (u64, u64) {
        let children = self.view.children.as_ref().map_or(0, |children| {
            plugins.data_revision(&self.plugin, &children.resource)
        });
        (
            plugins.data_revision(&self.plugin, &self.view.resource),
            children,
        )
    }

    /// Sends each read through the shell's tool commands. Each is answered
    /// once, through [`Self::finish`] (its page, its error, or nothing once
    /// the command timeout has passed) or [`Self::give_up`]. With no commands
    /// nothing is sent: the read waits for them ([`Self::send_unsent`]).
    pub(crate) fn send(&mut self, fetches: Vec<Fetch>, cx: &mut Context<TableState<Self>>) {
        let Some(conn) = self.connection.upgrade() else {
            return;
        };
        let timeout = conn.read(cx).command_timeout();
        for fetch in fetches {
            let command = conn.read(cx).tool_commands().map(|commands| {
                commands.plugin_items(&self.plugin, &fetch.resource, fetch.params.clone())
            });
            let Some(command) = command else {
                tracing::debug!("offline: the table asks nothing");
                self.unsent.retain(|held| held.target != fetch.target);
                self.unsent.push(fetch);
                continue;
            };
            self.reads = self.reads.wrapping_add(1);
            let read = self.reads;
            let timer = cx.background_executor().timer(timeout);
            let task = cx.spawn(async move |table, cx| {
                let answer = answered(command, timer).await;
                let _ = table.update(cx, |table, cx| {
                    table.delegate_mut().finish(read, answer, cx)
                });
            });
            self.in_flight.push(InFlight {
                read,
                fetch,
                _task: task,
            });
        }
    }

    /// Sends the reads that found no tool commands when they were asked,
    /// now that there may be some. Nothing when none waits; a read still
    /// without commands waits again. Whether a first page of the rows was
    /// sent: that read is the wake's own, and the revisions read nothing
    /// more. A read of anything else (the children, a later page) reads no
    /// moved revision.
    pub(crate) fn send_unsent(&mut self, cx: &mut Context<TableState<Self>>) -> bool {
        if self.unsent.is_empty() {
            return false;
        }
        let fetches = std::mem::take(&mut self.unsent);
        let first_page = fetches
            .iter()
            .any(|fetch| fetch.target == FetchTarget::Rows && fetch.params.after.is_none());
        self.send(fetches, cx);
        first_page && self.unsent.is_empty()
    }

    /// The answer of read `read`: `None` when the command timeout passed.
    /// A read given up already has been answered, and this one goes nowhere.
    fn finish(
        &mut self,
        read: u64,
        answer: Option<Result<ItemsPage, LinkError>>,
        cx: &mut Context<TableState<Self>>,
    ) {
        let Some(at) = self.in_flight.iter().position(|sent| sent.read == read) else {
            return;
        };
        let sent = self.in_flight.swap_remove(at);
        let page = match answer {
            Some(Ok(page)) => Ok(page),
            Some(Err(error)) => {
                tracing::debug!(
                    error = %error.logged(),
                    "a read of the records failed"
                );
                Err(failure(&error))
            }
            None => {
                tracing::warn!("the daemon did not answer a read of the records in time");
                Err(FetchFailure::Other(DAEMON_SILENT_TEXT.to_owned()))
            }
        };
        self.answer(&sent.fetch, page, cx);
    }

    /// Gives the model `fetch`'s answer, sends what it asks next, and
    /// carries a newer copy of the shell's selected record to it.
    fn answer(
        &mut self,
        fetch: &Fetch,
        page: Result<ItemsPage, FetchFailure>,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.rows_answered |= fetch.target == FetchTarget::Rows;
        let next = self.model.answer(fetch, page);
        self.changed_model(next.into_iter().collect(), cx);
        self.carry_selected(cx);
    }

    /// The shell's selected record, when this table holds a copy of it (the
    /// same plugin, resource and id), takes that copy: the state keeps it
    /// only when it is no older ([`ShellState::refresh_selected`]).
    fn carry_selected(&self, cx: &mut App) {
        let Some(plugins) = self.plugins.upgrade() else {
            return;
        };
        let held = {
            let Some(selected) = plugins.read(cx).selected_record() else {
                return;
            };
            if selected.plugin_id != self.plugin {
                return;
            }
            self.held(&selected.resource, &selected.item.id)
                .map(|item| (selected.resource.clone(), item.clone()))
        };
        if let Some((resource, item)) = held {
            plugins.update(cx, |plugins, cx| {
                plugins.refresh_selected(&self.plugin, &resource, &item, cx)
            });
        }
    }

    /// The record `id` of `resource` as the table holds it: one of its
    /// records, or of the children drawn under them.
    fn held(&self, resource: &str, id: &str) -> Option<&ResourceItem> {
        if resource == self.view.resource {
            return self.model.records().iter().find(|item| item.id == id);
        }
        if self
            .view
            .children
            .as_ref()
            .is_none_or(|children| children.resource != resource)
        {
            return None;
        }
        self.rows.iter().find_map(|row| match *row {
            RowRef::Child { parent, index } => {
                self.model.child(parent, index).filter(|item| item.id == id)
            }
            _ => None,
        })
    }

    /// The connection dropped: every read in flight is answered as not
    /// connected now, since its answer may never come.
    pub(crate) fn give_up(&mut self, cx: &mut Context<TableState<Self>>) {
        if self.in_flight.is_empty() && self.unsent.is_empty() {
            return;
        }
        tracing::debug!(
            reads = self.in_flight.len(),
            held = self.unsent.len(),
            "the connection dropped while the table read"
        );
        for sent in std::mem::take(&mut self.in_flight) {
            let failed = Err(FetchFailure::Other(NOT_CONNECTED_TEXT.to_owned()));
            self.answer(&sent.fetch, failed, cx);
        }
        self.answer_held(cx);
    }

    /// Answers the reads held for want of commands as not connected, so the
    /// model does not wait for them: they are not sent later, and the table
    /// reads again when it is next asked to.
    fn answer_held(&mut self, cx: &mut Context<TableState<Self>>) {
        for fetch in std::mem::take(&mut self.unsent) {
            let failed = Err(FetchFailure::Other(NOT_CONNECTED_TEXT.to_owned()));
            self.answer(&fetch, failed, cx);
        }
    }

    /// The records of the rows (`rows`) or of the expanded rows (`children`)
    /// may have changed: reads them again.
    pub(crate) fn changed(
        &mut self,
        rows: bool,
        children: bool,
        cx: &mut Context<TableState<Self>>,
    ) {
        let fetches = self.model.changed(rows, children);
        self.changed_model(fetches, cx);
    }

    /// Lists under `filter` from its first page: the model starts over, so
    /// the table goes back to its first row with nothing selected
    /// ([`Self::changed_model`]). A read in flight is answered, and dropped.
    pub(crate) fn set_filter(
        &mut self,
        filter: Map<String, Value>,
        cx: &mut Context<TableState<Self>>,
    ) {
        tracing::debug!("the table's filter changed");
        let fetch = self.model.set_filter(filter);
        self.changed_model(vec![fetch], cx);
    }

    /// The filter the table lists under.
    pub(crate) fn filter(&self) -> &Map<String, Value> {
        &self.model.query().filter
    }

    /// The view's columns, as the headers show them.
    pub(crate) fn columns(&self) -> &[ColumnVm] {
        &self.columns
    }

    /// The sort the table lists in now.
    pub(crate) fn query_sort(&self) -> &SortInfo {
        &self.model.query().sort
    }

    /// Sets `choice`: what `perform_sort` does today (`sort_by` or `reset_sort`, the read
    /// from the first page), then `refresh_columns`, since only the kit's own header click
    /// updates the kit's record of each column's sort. `perform_sort` maps the kit's
    /// `ColumnSort` to a `SortChoice` and calls this; so does the Sort menu.
    ///
    /// A column that is not one of the view's sortable ones sorts nothing:
    /// neither the headers nor the menu offer one.
    pub(crate) fn sort_to(
        &mut self,
        choice: SortChoice,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let fetch = match choice {
            SortChoice::Column { col, dir } => {
                let Some(key) = self
                    .columns
                    .get(col)
                    .filter(|column| column.sortable)
                    .map(|column| column.key.clone())
                else {
                    return;
                };
                self.model.sort_by(&key, dir)
            }
            SortChoice::ViewSort => self.model.reset_sort(),
        };
        tracing::debug!(?choice, "the table's sort changed");
        // The headers show the sort again: a column the kit left on another
        // way (the view's own sort's, after a header click back to it; any,
        // after the menu) is read from `column` once more.
        cx.defer_in(window, |table, _, cx| refresh_columns(table, cx));
        self.changed_model(vec![fetch], cx);
    }

    /// The tool's view and its resource's fields, as the table was built
    /// from them; and the plugin's id.
    pub(crate) fn view(&self) -> &ViewInfo {
        &self.view
    }

    pub(crate) fn fields(&self) -> &[FieldInfo] {
        &self.fields
    }

    pub(crate) fn plugin(&self) -> &str {
        &self.plugin
    }

    /// `Try again`: only after a failed read, since at another moment the
    /// model would give up a read in flight for a refresh.
    pub(crate) fn retry(&mut self, cx: &mut Context<TableState<Self>>) {
        if !self.model.failed() {
            return;
        }
        let fetch = self.model.retry();
        self.changed_model(vec![fetch], cx);
    }

    /// Whether the records have marks: the tool's view is offered an action
    /// that takes a selection. Turning them off clears them.
    pub(crate) fn set_marks_offered(&mut self, offered: bool, cx: &mut Context<TableState<Self>>) {
        if self.marks_offered == offered {
            return;
        }
        self.marks_offered = offered;
        if !offered {
            self.marks.clear();
        }
        cx.notify();
    }

    /// Toggles the mark of the record in drawn row `row`. A child row, a
    /// children note, a row that is not drawn and a table with no marks
    /// offered are no record: nothing changes. At [`MAX_SELECTION`] marks a
    /// new one is refused ([`MarkOutcome::Full`]).
    pub fn toggle_mark(&mut self, row: usize, cx: &mut Context<TableState<Self>>) -> MarkOutcome {
        let Some(&RowRef::Record(record)) = self.rows.get(row) else {
            return MarkOutcome::NotARecord;
        };
        self.toggle_record_mark(record, cx)
    }

    /// Toggles the mark of the record at index `record` of the model's
    /// records.
    fn toggle_record_mark(
        &mut self,
        record: usize,
        cx: &mut Context<TableState<Self>>,
    ) -> MarkOutcome {
        let Some(id) = self.record_id(record).map(str::to_owned) else {
            return MarkOutcome::NotARecord;
        };
        if !self.marks_offered {
            return MarkOutcome::NotARecord;
        }
        let outcome = match self.marks.iter().position(|marked| *marked == id) {
            Some(at) => {
                self.marks.remove(at);
                MarkOutcome::Unmarked
            }
            None if self.marks.len() >= MAX_SELECTION => MarkOutcome::Full,
            None => {
                self.marks.push(id);
                MarkOutcome::Marked
            }
        };
        if outcome != MarkOutcome::Full {
            cx.notify();
        }
        outcome
    }

    /// The records marked, in the table's order: each one's id and title.
    pub fn marked(&self) -> Vec<OfferTarget> {
        self.model
            .records()
            .iter()
            .filter(|item| self.marks.contains(&item.id))
            .map(|item| OfferTarget {
                id: item.id.clone(),
                title: item.title.clone(),
            })
            .collect()
    }

    /// Unmarks every record.
    pub(crate) fn clear_marks(&mut self, cx: &mut Context<TableState<Self>>) {
        if !self.marks.is_empty() {
            self.marks.clear();
            cx.notify();
        }
    }

    /// The mark of record `record`: a checkbox named `Select <title>`, no tab
    /// stop, whose click toggles the mark and stops there, so it neither
    /// selects the row nor shows the detail. A fifty-first mark is said.
    fn mark(&self, record: usize, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let item = self.model.records().get(record);
        let title = item
            .map(|item| shown_text(&item.title, MAX_SHOWN_LABEL_CHARS))
            .unwrap_or_default();
        let marked = item.is_some_and(|item| self.marks.contains(&item.id));
        let name = format!("{SELECT_LABEL} {title}").trim_end().to_owned();
        Checkbox::new(mark_id(record))
            .small()
            .tab_stop(false)
            .checked(marked)
            .accessibility_label(name)
            .on_click(cx.listener(move |table, _: &bool, window, cx| {
                cx.stop_propagation();
                if table.delegate_mut().toggle_record_mark(record, cx) == MarkOutcome::Full {
                    say_selection_full(window, cx);
                }
            }))
    }

    fn toggle(&mut self, record: usize, cx: &mut Context<TableState<Self>>) {
        let fetch = self.model.toggle(record);
        self.changed_model(fetch.into_iter().collect(), cx);
    }

    /// Right on drawn row `row` (the tree's Right).
    ///
    /// A collapsed record row of a view with children expands, through the
    /// disclosure's own toggle (so the 20-row limit holds as it does for a
    /// click); an expanded one moves the selection to its first child row,
    /// and does nothing while a children note is drawn under it in its
    /// place. Any other row has no children: nothing.
    pub(crate) fn right(&mut self, row: usize, cx: &mut Context<TableState<Self>>) -> KeyMove {
        let Some(&RowRef::Record(record)) = self.rows.get(row) else {
            return KeyMove::Nothing;
        };
        if self.view.children.is_none() {
            return KeyMove::Nothing;
        }
        if !self.model.expanded(record) {
            self.toggle(record, cx);
            return KeyMove::Toggled;
        }
        match self.rows.get(row + 1) {
            Some(&RowRef::Child { parent, .. }) if parent == record => KeyMove::Select(row + 1),
            _ => KeyMove::Nothing,
        }
    }

    /// Left on drawn row `row` (the tree's Left).
    ///
    /// An expanded record row collapses, through the disclosure's own
    /// toggle; a child row or a children note moves the selection to its
    /// parent's row. A collapsed record row is a top-level row: nothing.
    pub(crate) fn left(&mut self, row: usize, cx: &mut Context<TableState<Self>>) -> KeyMove {
        match self.rows.get(row).copied() {
            Some(RowRef::Record(record)) if self.model.expanded(record) => {
                self.toggle(record, cx);
                KeyMove::Toggled
            }
            Some(RowRef::Child { parent, .. } | RowRef::ChildNote { parent }) => self
                .rows
                .iter()
                .position(|drawn| *drawn == RowRef::Record(parent))
                .map_or(KeyMove::Nothing, KeyMove::Select),
            _ => KeyMove::Nothing,
        }
    }

    /// After every change of the model: its rows read again, `fetches` sent,
    /// and the table drawn again. When the model started over (a sort, a
    /// `Try again` with no rows, a filter), the table goes back to its
    /// first row and nothing is selected; otherwise the selection stays on
    /// what it shows. Both are done once the kit's table is free
    /// ([`follow_rows`]).
    fn changed_model(&mut self, fetches: Vec<Fetch>, cx: &mut Context<TableState<Self>>) {
        let started_over = match fetches.iter().find(|f| f.generation != self.generation) {
            Some(fetch) => {
                self.generation = fetch.generation;
                self.selected = None;
                self.marks.clear();
                true
            }
            None => false,
        };
        // A mark whose record the model no longer holds is dropped.
        let model = &self.model;
        self.marks
            .retain(|id| model.records().iter().any(|item| item.id == *id));
        self.rows = self.model.rows();
        if started_over {
            // What was held for the order or the filter the table left is of
            // no use under the new one.
            self.unsent.clear();
        }
        self.send(fetches, cx);
        if started_over || self.selected.is_some() {
            let table = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = table.update(cx, |table, cx| follow_rows(table, started_over, cx));
            });
        }
        cx.notify();
    }

    /// The kit selected drawn row `row`, or nothing: remembers what it
    /// shows. When the person selected it (with the mouse or the keys, not
    /// the table putting its selection back on the record it showed), a
    /// record row or a child row is returned, with its resource: what the
    /// shell's detail is to show. A children note, and nothing selected,
    /// return nothing; the detail keeps what it shows.
    pub(crate) fn select(&mut self, row: Option<usize>) -> Option<(String, ResourceItem)> {
        let own = row.is_some() && self.following == row;
        self.following = None;
        self.selected = row.and_then(|row| self.key_of(*self.rows.get(row)?));
        if own {
            return None;
        }
        match *self.rows.get(row?)? {
            RowRef::Record(record) => {
                let item = self.model.records().get(record)?;
                Some((self.view.resource.clone(), item.clone()))
            }
            RowRef::Child { parent, index } => {
                let resource = self.view.children.as_ref()?.resource.clone();
                Some((resource, self.model.child(parent, index)?.clone()))
            }
            RowRef::ChildNote { .. } => None,
        }
    }

    /// The drawn row that shows what was selected, if one still does.
    fn selected_row(&self) -> Option<usize> {
        let key = self.selected.as_ref()?;
        self.rows.iter().position(|row| self.row_is(*row, key))
    }

    /// When what was selected is a child row or a children note that a
    /// collapse removed, the row of its parent, which is drawn collapsed. A
    /// child that is gone from under a parent still expanded (a refresh no
    /// longer lists it) has none.
    fn collapsed_parent_row(&self) -> Option<usize> {
        let parent = match self.selected.as_ref()? {
            RowKey::Child { parent, .. } | RowKey::ChildNote(parent) => parent,
            RowKey::Record(_) => return None,
        };
        let record = self
            .model
            .records()
            .iter()
            .position(|item| item.id == *parent)?;
        if self.model.expanded(record) {
            return None;
        }
        self.rows
            .iter()
            .position(|row| *row == RowRef::Record(record))
    }

    fn record_id(&self, record: usize) -> Option<&str> {
        self.model
            .records()
            .get(record)
            .map(|item| item.id.as_str())
    }

    fn key_of(&self, row: RowRef) -> Option<RowKey> {
        Some(match row {
            RowRef::Record(record) => RowKey::Record(self.record_id(record)?.to_owned()),
            RowRef::Child { parent, index } => RowKey::Child {
                parent: self.record_id(parent)?.to_owned(),
                child: self.model.child(parent, index)?.id.clone(),
            },
            RowRef::ChildNote { parent } => RowKey::ChildNote(self.record_id(parent)?.to_owned()),
        })
    }

    fn row_is(&self, row: RowRef, key: &RowKey) -> bool {
        match (row, key) {
            (RowRef::Record(record), RowKey::Record(id)) => self.record_id(record) == Some(id),
            (RowRef::Child { parent, index }, RowKey::Child { parent: p, child }) => {
                self.record_id(parent) == Some(p)
                    && self
                        .model
                        .child(parent, index)
                        .is_some_and(|item| item.id == *child)
            }
            (RowRef::ChildNote { parent }, RowKey::ChildNote(p)) => {
                self.record_id(parent) == Some(p)
            }
            _ => false,
        }
    }

    /// What the table says, as the model words it: loading, empty, failed
    /// or full.
    pub(crate) fn note(&self, cx: &App) -> Option<String> {
        let synced_once = self.plugins.upgrade().is_some_and(|plugins| {
            plugins
                .read(cx)
                .plugins()
                .resource(&self.plugin, &self.view.resource)
                .is_some_and(|resource| resource.last_ok_at.is_some())
        });
        self.model.note(synced_once)
    }

    /// The last read of the rows failed: `Try again` is offered.
    pub(crate) fn failed(&self) -> bool {
        self.model.failed()
    }

    pub(crate) fn has_rows(&self) -> bool {
        !self.rows.is_empty()
    }

    /// The time the cells' ages are counted to.
    fn now(&self, cx: &App) -> Option<DateTime<Utc>> {
        let conn = self.connection.upgrade()?;
        let now = conn.read(cx).now().with_timezone(&Utc);
        Some(now)
    }

    /// The cell of the drawn row `row` in column `col`; a children note is
    /// a text in the first column.
    fn cell_at(&self, row: RowRef, col: usize, now: DateTime<Utc>) -> Option<Cell> {
        match row {
            RowRef::Record(record) => {
                let item = self.model.records().get(record)?;
                Some(cell(item, self.columns.get(col)?, &self.fields, now))
            }
            // Only the asked slot is built: a child row's cells are asked
            // for one at a time.
            RowRef::Child { parent, index } => {
                let child = self.model.child(parent, index)?;
                let slots = self.columns.len();
                (col < slots).then(|| {
                    child_cell(
                        child,
                        &self.child_columns,
                        &self.child_fields,
                        slots,
                        col,
                        now,
                    )
                })
            }
            RowRef::ChildNote { parent } => (col == 0)
                .then(|| self.model.child_note(parent))
                .flatten()
                .map(Cell::Text),
        }
    }

    /// What the cell reads, for assistive technology and the dump.
    fn text_at(&self, row: usize, col: usize, cx: &App) -> Option<String> {
        let row = self.rows.get(row).copied()?;
        let now = self.now(cx)?;
        Some(self.cell_at(row, col, now)?.text())
    }

    /// The disclosure of record `record`, a button whose click expands or
    /// collapses the record and does not select the row, named `Expand
    /// <title>` or `Collapse <title>`. It is no tab stop, so the table is
    /// one: from the keyboard, Right and Left on the selected row do what
    /// it does.
    fn disclosure(
        &self,
        record: usize,
        color: Hsla,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let expanded = self.model.expanded(record);
        let title = self
            .model
            .records()
            .get(record)
            .map(|item| shown_text(&item.title, MAX_SHOWN_LABEL_CHARS))
            .unwrap_or_default();
        let verb = if expanded {
            COLLAPSE_LABEL
        } else {
            EXPAND_LABEL
        };
        let name = format!("{verb} {title}").trim_end().to_owned();
        Button::new(disclosure_id(record))
            .ghost()
            .xsmall()
            .flex_none()
            .tab_stop(false)
            .icon(
                Icon::new(if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .text_color(color),
            )
            .accessibility_label(name)
            .aria_expanded(expanded)
            .on_click(cx.listener(move |table, _, _, cx| {
                cx.stop_propagation();
                table.delegate_mut().toggle(record, cx);
            }))
    }
}

/// Says that a selection holds the most records one action takes, in a
/// notification of the window's own.
pub(crate) fn say_selection_full(window: &mut Window, cx: &mut App) {
    notify_text(NotificationType::Warning, SELECTION_FULL_TEXT, window, cx);
}

/// The colours a cell is drawn in, from the theme's tokens.
struct CellPaint {
    /// A chip's background.
    muted: Hsla,
    /// Tags, a value an enum does not list, and a children note.
    muted_foreground: Hsla,
}

impl CellPaint {
    fn new(native: Option<&NativeTheme>, cx: &App) -> Self {
        Self {
            muted: token_paint(native, "muted", cx),
            muted_foreground: token_paint(native, "muted-foreground", cx),
        }
    }
}

/// `text` on one line, as wide as its cell, cut with an ellipsis.
fn one_line(text: String) -> Div {
    div()
        .w_full()
        .min_w_0()
        .truncate()
        .child(SharedString::from(text))
}

fn chip(label: &str, color: Hsla, background: Hsla) -> Div {
    div()
        .min_w_0()
        .px_1()
        .rounded_sm()
        .bg(background)
        .text_color(color)
        .truncate()
        .child(SharedString::from(label.to_owned()))
}

/// A cell as drawn: one line, clipped by its column.
fn cell_element(
    cell: Cell,
    native: Option<&NativeTheme>,
    paint: &CellPaint,
    cx: &App,
) -> AnyElement {
    match cell {
        Cell::Empty => div().into_any_element(),
        Cell::Text(text) => one_line(text).into_any_element(),
        // On the right of its cell, as wide as it is, cut when it is wider.
        Cell::Figure(text) => h_flex()
            .w_full()
            .min_w_0()
            .justify_end()
            .child(
                div()
                    .id(TOOL_FIGURE_ID)
                    .test_support()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(text)),
            )
            .into_any_element(),
        labeled @ Cell::Labeled { .. } => one_line(labeled.text()).into_any_element(),
        Cell::Chip { label, token } => h_flex()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .child(chip(&label, token_paint(native, token, cx), paint.muted))
            .into_any_element(),
        Cell::Chips(chips) => h_flex()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .gap_1()
            .children(chips.iter().map(|label| {
                chip(label, paint.muted_foreground, paint.muted)
                    .flex_shrink_0()
                    .max_w(px(CHIP_WIDTH))
            }))
            .into_any_element(),
    }
}

/// What the table says (`text`, a status named by it, on at most two lines)
/// in `color`, and `Try again` beside it when `retry` is given.
pub(crate) fn note_line(text: String, color: Hsla, retry: Option<Retry>) -> impl IntoElement {
    let text = SharedString::from(text);
    h_flex()
        .w_full()
        .gap_2()
        .items_center()
        .child(
            div()
                .id(TOOL_NOTE_ID)
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(color)
                .line_clamp(2)
                .child(text),
        )
        .when_some(retry, |row, retry| {
            row.child(
                Button::new(TOOL_TRY_AGAIN_ID)
                    .label(TRY_AGAIN_LABEL)
                    .outline()
                    .small()
                    .flex_none()
                    .accessibility_label(TRY_AGAIN_LABEL)
                    .on_click(retry),
            )
        })
}

/// After a change of the model, once the kit's table is free: a table that
/// started over shows its first row with nothing selected (its old place is
/// past the end of the new rows, and would read the next page unasked); any
/// other keeps its place, and its selection on what it showed; on its
/// parent's row, as the person's own selection, when a collapse removed a
/// selected child row or children note; or none when that is gone.
fn follow_rows(
    table: &mut TableState<ToolTable>,
    started_over: bool,
    cx: &mut Context<TableState<ToolTable>>,
) {
    if started_over {
        table.clear_selection(cx);
        table.scroll_to_row(0, cx);
        return;
    }
    let wanted = table.delegate().selected_row();
    if table.selected_row() == wanted {
        return;
    }
    match wanted {
        Some(row) => {
            // The kit says it selected the row: not the person.
            table.delegate_mut().following = Some(row);
            table.set_selected_row(row, cx)
        }
        None => match table.delegate().collapsed_parent_row() {
            // Not marked as the table's own: the detail shows the parent.
            Some(parent) => table.set_selected_row(parent, cx),
            None => table.clear_selection(cx),
        },
    }
}

/// Reads the columns again (the sort each shows), keeping their widths.
fn refresh_columns(table: &mut TableState<ToolTable>, cx: &mut Context<TableState<ToolTable>>) {
    let widths = (0..table.delegate().columns.len())
        .map(|col| table.col_width(col))
        .collect();
    table.delegate_mut().widths = widths;
    table.refresh(cx);
    cx.notify();
}

impl TableDelegate for ToolTable {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    /// The view's column `col`: sortable ones with the current sort's
    /// direction shown, numbers on the right. Columns do not move: the
    /// cells are drawn in the view's order.
    fn column(&self, col: usize, _: &App) -> Column {
        let Some(vm) = self.columns.get(col) else {
            return Column::new("", "");
        };
        let width = self
            .widths
            .get(col)
            .copied()
            .flatten()
            .unwrap_or(px(if vm.key == "title" {
                TITLE_WIDTH
            } else {
                COLUMN_WIDTH
            }));
        let sort = &self.model.query().sort;
        Column::new(vm.key.clone(), vm.label.clone())
            .width(width)
            .movable(false)
            .when(vm.sortable, |column| match sort.dir.as_str() {
                "asc" if sort.by == vm.key => column.ascending(),
                "desc" if sort.by == vm.key => column.descending(),
                _ => column.sortable(),
            })
            .when(vm.right_aligned(), Column::text_right)
    }

    /// A click on a sortable header: the kit stepped that column's sort
    /// (unsorted, descending, ascending, back to the view's own), and this
    /// sets it through [`ToolTable::sort_to`], the Sort menu's path too.
    fn perform_sort(
        &mut self,
        col: usize,
        sort: ColumnSort,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let choice = match sort {
            ColumnSort::Ascending => SortChoice::Column { col, dir: "asc" },
            ColumnSort::Descending => SortChoice::Column { col, dir: "desc" },
            ColumnSort::Default => SortChoice::ViewSort,
        };
        self.sort_to(choice, window, cx);
    }

    fn render_th(
        &mut self,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let label = self
            .columns
            .get(col)
            .map(|column| column.label.clone())
            .unwrap_or_default();
        one_line(label)
    }

    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let (Some(drawn), Some(conn)) = (self.rows.get(row).copied(), self.connection.upgrade())
        else {
            return div().into_any_element();
        };
        let native = self
            .appearance
            .upgrade()
            .and_then(|appearance| appearance.read(cx).native_theme());
        let now = conn.read(cx).now().with_timezone(&Utc);
        let paint = CellPaint::new(native, cx);
        let content = self
            .cell_at(drawn, col, now)
            .map(|cell| cell_element(cell, native, &paint, cx));
        let frame = div().w_full().min_w_0().overflow_hidden();
        match drawn {
            RowRef::Record(record)
                if col == 0 && (self.marks_offered || self.view.children.is_some()) =>
            {
                frame
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(self.marks_offered, |cell| cell.child(self.mark(record, cx)))
                    .when(self.view.children.is_some(), |cell| {
                        cell.child(self.disclosure(record, paint.muted_foreground, cx))
                    })
                    .children(content)
                    .into_any_element()
            }
            RowRef::Child { .. } if col == 0 => frame.pl_5().children(content).into_any_element(),
            RowRef::ChildNote { .. } => frame
                .pl_5()
                .text_color(paint.muted_foreground)
                .children(content)
                .into_any_element(),
            _ => frame.children(content).into_any_element(),
        }
    }

    fn cell_label(&self, row: usize, col: usize, cx: &App) -> Option<SharedString> {
        self.text_at(row, col, cx)
            .filter(|text| !text.is_empty())
            .map(SharedString::from)
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let failed = self.model.failed();
        let native = self
            .appearance
            .upgrade()
            .and_then(|appearance| appearance.read(cx).native_theme());
        let color = token_paint(
            native,
            if failed {
                "destructive"
            } else {
                "muted-foreground"
            },
            cx,
        );
        let retry =
            failed.then(|| {
                Box::new(cx.listener(|table: &mut TableState<Self>, _, _, cx| {
                    table.delegate_mut().retry(cx)
                })) as Retry
            });
        let text = self.note(cx).unwrap_or_default();
        v_flex()
            .size_full()
            .p_3()
            .child(note_line(text, color, retry))
    }

    /// While the table's first page is read, and offline for ever. A later
    /// read of a first page is drawn by [`Self::render_empty`], under the
    /// headers.
    fn loading(&self, _: &App) -> bool {
        !self.rows_answered && self.model.note(true).as_deref() == Some(LOADING_TEXT)
    }

    fn render_loading(
        &mut self,
        _: Size,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let native = self
            .appearance
            .upgrade()
            .and_then(|appearance| appearance.read(cx).native_theme());
        let (_, foreground) = region_paint(native, Region::RightPane, cx);
        div()
            .size_full()
            .p_3()
            .child(note_line(LOADING_TEXT.to_owned(), foreground, None))
    }

    fn has_more(&self, _: &App) -> bool {
        self.model.has_more()
    }

    fn load_more(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        if let Some(fetch) = self.model.more() {
            self.changed_model(vec![fetch], cx);
        }
    }

    fn cell_text(&self, row: usize, col: usize, cx: &App) -> String {
        self.text_at(row, col, cx).unwrap_or_default()
    }
}
