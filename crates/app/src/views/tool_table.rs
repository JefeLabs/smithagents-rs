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
//! model collapsed is never drawn open.

use chrono::{DateTime, Utc};
use gpui_kit::component::button::Button;
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{h_flex, v_flex, Icon, IconName, Sizable as _, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, WeakEntity, Window,
};
use smithagents_client::ClientError;
use smithagents_core::plugin::{FieldInfo, ItemsPage, SortInfo, ToolInfo, ViewInfo};
use smithagents_theme::native::NativeTheme;

use crate::link::LinkError;
use crate::plugins_model::PluginsModel;
use crate::shell_state::ShellState;
use crate::table_vm::{
    cell, child_cells, columns, Cell, ColumnVm, Fetch, FetchFailure, FetchTarget, RowRef,
    TableModel, LOADING_TEXT, TRY_AGAIN_LABEL,
};
use crate::theme_adapter::{region_paint, token_paint, Region};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS};
use crate::view_models::{command_error_text, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::answered;

/// Element id of the frame the table is drawn in.
pub const TOOL_TABLE_ID: &str = "tool-table";
/// Element id of what the table says (a status): loading, empty, failed or
/// full. With no rows it is drawn in the table's place, else under it.
pub const TOOL_NOTE_ID: &str = "tool-note";
/// Element id of the `Try again` button, drawn beside the note after a
/// failed read.
pub const TOOL_TRY_AGAIN_ID: &str = "tool-try-again";
const DISCLOSURE_ID: &str = "tool-disclosure";

/// The disclosure of record row `row`: the record at that index of the
/// model's records, whatever rows of children are drawn above it.
pub fn disclosure_id(row: usize) -> ElementId {
    (DISCLOSURE_ID, row).into()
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
    state: WeakEntity<ShellState>,
    plugin: String,
    /// The tool's view and its resources' fields as the table was built
    /// from them; a view that changes gets a new table.
    view: ViewInfo,
    fields: Vec<FieldInfo>,
    child_fields: Vec<FieldInfo>,
    columns: Vec<ColumnVm>,
    child_columns: Vec<ColumnVm>,
    /// The accessible name of a disclosure: the children's resource label.
    children_label: SharedString,
    model: TableModel,
    /// The model was given an answer to a read of its rows: from then on a
    /// read of the first page (after a sort, say) says `Loading…` under the
    /// headers, so their sort buttons stay, and not in the table's place.
    rows_answered: bool,
    /// The model's rows as of its last change.
    rows: Vec<RowRef>,
    /// The widths of the columns, kept when the columns are read again.
    widths: Vec<Option<Pixels>>,
    in_flight: Vec<InFlight>,
    reads: u64,
}

/// The fields of `kind` as the model holds them; none while not known.
fn resource_fields<'m>(plugins: &'m PluginsModel, plugin: &str, kind: &str) -> &'m [FieldInfo] {
    plugins
        .resource(plugin, kind)
        .map_or(&[], |resource| resource.fields.as_slice())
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
    pub(crate) fn new(
        state: &Entity<ShellState>,
        tool_id: &str,
        cx: &App,
    ) -> (Self, Option<Fetch>) {
        let plugins = state.read(cx).model().plugins();
        let tool = plugins.tool(tool_id);
        let plugin = tool.map_or_else(String::new, |tool| tool.plugin_id.clone());
        let view = tool.map_or_else(unlisted_view, |tool| tool.view.clone());
        let fields = resource_fields(plugins, &plugin, &view.resource).to_vec();
        let (child_fields, child_columns, children_label) = match &view.children {
            Some(children) => {
                let fields = resource_fields(plugins, &plugin, &children.resource).to_vec();
                let label = plugins
                    .resource(&plugin, &children.resource)
                    .map(|resource| shown_text(&resource.label, MAX_SHOWN_LABEL_CHARS))
                    .filter(|label| !label.is_empty())
                    .unwrap_or_else(|| shown_text(&children.resource, MAX_SHOWN_LABEL_CHARS));
                let child_columns = columns(&children.columns, &fields);
                (fields, child_columns, label)
            }
            None => (Vec::new(), Vec::new(), String::new()),
        };
        let (model, first) = TableModel::new(&view);
        let table = ToolTable {
            state: state.downgrade(),
            columns: columns(&view.columns, &fields),
            widths: Vec::new(),
            rows: model.rows(),
            plugin,
            view,
            fields,
            child_fields,
            child_columns,
            children_label: children_label.into(),
            model,
            rows_answered: false,
            in_flight: Vec::new(),
            reads: 0,
        };
        (table, tool.is_some().then_some(first))
    }

    /// Whether the table was built from `tool` as the model now has it: its
    /// view, and its resources' fields.
    pub(crate) fn built_for(&self, tool: &ToolInfo, plugins: &PluginsModel) -> bool {
        let children_fields = || match &tool.view.children {
            Some(children) => resource_fields(plugins, &tool.plugin_id, &children.resource),
            None => &[],
        };
        self.plugin == tool.plugin_id
            && self.view == tool.view
            && self.fields == resource_fields(plugins, &tool.plugin_id, &tool.view.resource)
            && self.child_fields == children_fields()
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
    /// the command timeout has passed) or [`Self::give_up`]. Offline nothing
    /// is sent.
    pub(crate) fn send(&mut self, fetches: Vec<Fetch>, cx: &mut Context<TableState<Self>>) {
        let Some(state) = self.state.upgrade() else {
            return;
        };
        let timeout = state.read(cx).command_timeout();
        for fetch in fetches {
            let command = state.read(cx).tool_commands().map(|commands| {
                commands.plugin_items(&self.plugin, &fetch.resource, fetch.params.clone())
            });
            let Some(command) = command else {
                tracing::debug!(plugin = %self.plugin, "offline: the table asks nothing");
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
                tracing::debug!(plugin = %self.plugin, "a read of the records failed: {error}");
                Err(failure(&error))
            }
            None => {
                tracing::warn!(plugin = %self.plugin, "the daemon did not answer a read of the records in time");
                Err(FetchFailure::Other(DAEMON_SILENT_TEXT.to_owned()))
            }
        };
        self.answer(&sent.fetch, page, cx);
    }

    /// Gives the model `fetch`'s answer, and sends what it asks next.
    fn answer(
        &mut self,
        fetch: &Fetch,
        page: Result<ItemsPage, FetchFailure>,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.rows_answered |= fetch.target == FetchTarget::Rows;
        let next = self.model.answer(fetch, page);
        self.changed_model(next.into_iter().collect(), cx);
    }

    /// The connection dropped: every read in flight is answered as not
    /// connected now, since its answer may never come.
    pub(crate) fn give_up(&mut self, cx: &mut Context<TableState<Self>>) {
        if self.in_flight.is_empty() {
            return;
        }
        tracing::debug!(
            plugin = %self.plugin,
            reads = self.in_flight.len(),
            "the connection dropped while the table read"
        );
        for sent in std::mem::take(&mut self.in_flight) {
            let failed = Err(FetchFailure::Other(NOT_CONNECTED_TEXT.to_owned()));
            self.answer(&sent.fetch, failed, cx);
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

    /// `Try again`: only after a failed read, since at another moment the
    /// model would give up a read in flight for a refresh.
    pub(crate) fn retry(&mut self, cx: &mut Context<TableState<Self>>) {
        if !self.model.failed() {
            return;
        }
        let fetch = self.model.retry();
        self.changed_model(vec![fetch], cx);
    }

    fn toggle(&mut self, record: usize, cx: &mut Context<TableState<Self>>) {
        let fetch = self.model.toggle(record);
        self.changed_model(fetch.into_iter().collect(), cx);
    }

    /// After every change of the model: its rows read again, `fetches` sent,
    /// and the table drawn again.
    fn changed_model(&mut self, fetches: Vec<Fetch>, cx: &mut Context<TableState<Self>>) {
        self.rows = self.model.rows();
        self.send(fetches, cx);
        cx.notify();
    }

    /// What the table says, as the model words it: loading, empty, failed
    /// or full.
    pub(crate) fn note(&self, cx: &App) -> Option<String> {
        let synced_once = self.state.upgrade().is_some_and(|state| {
            state
                .read(cx)
                .model()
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
        let state = self.state.upgrade()?;
        let now = state.read(cx).now().with_timezone(&Utc);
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
            RowRef::Child { parent, index } => {
                let child = self.model.child(parent, index)?;
                child_cells(
                    child,
                    &self.child_columns,
                    &self.child_fields,
                    self.columns.len(),
                    now,
                )
                .into_iter()
                .nth(col)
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

    /// The disclosure of record `record`: its click expands or collapses it
    /// and does not select the row.
    fn disclosure(
        &self,
        record: usize,
        color: Hsla,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let expanded = self.model.expanded(record);
        div()
            .id(disclosure_id(record))
            .role(Role::Button)
            .test_support()
            .aria_label(self.children_label.clone())
            .aria_expanded(expanded)
            .flex_none()
            .cursor_pointer()
            .on_click(cx.listener(move |table, _, _, cx| {
                cx.stop_propagation();
                table.delegate_mut().toggle(record, cx);
            }))
            .child(
                Icon::new(if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size_4()
                .text_color(color),
            )
    }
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
        Cell::Text(text) | Cell::Figure(text) => one_line(text).into_any_element(),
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

    fn perform_sort(
        &mut self,
        col: usize,
        sort: ColumnSort,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        let Some(key) = self.columns.get(col).map(|column| column.key.clone()) else {
            return;
        };
        let fetch = match sort {
            ColumnSort::Ascending => self.model.sort_by(&key, "asc"),
            ColumnSort::Descending => self.model.sort_by(&key, "desc"),
            ColumnSort::Default => {
                // Back to the view's sort, which its own column shows again.
                cx.defer_in(window, |table, _, cx| refresh_columns(table, cx));
                self.model.reset_sort()
            }
        };
        tracing::debug!(plugin = %self.plugin, ?sort, "the table's sort changed");
        self.changed_model(vec![fetch], cx);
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
        let (Some(drawn), Some(state)) = (self.rows.get(row).copied(), self.state.upgrade()) else {
            return div().into_any_element();
        };
        let (native, now) = {
            let state = state.read(cx);
            (state.shared_native_theme(), state.now().with_timezone(&Utc))
        };
        let paint = CellPaint::new(native.as_deref(), cx);
        let content = self
            .cell_at(drawn, col, now)
            .map(|cell| cell_element(cell, native.as_deref(), &paint, cx));
        let frame = div().w_full().min_w_0().overflow_hidden();
        match drawn {
            RowRef::Record(record) if col == 0 && self.view.children.is_some() => frame
                .flex()
                .items_center()
                .gap_1()
                .child(self.disclosure(record, paint.muted_foreground, cx))
                .children(content)
                .into_any_element(),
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
            .state
            .upgrade()
            .and_then(|state| state.read(cx).shared_native_theme());
        let color = token_paint(
            native.as_deref(),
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
            .state
            .upgrade()
            .and_then(|state| state.read(cx).shared_native_theme());
        let (_, foreground) = region_paint(native.as_deref(), Region::RightPane, cx);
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
