//! A plugin tool's view ([`ToolView`]): its heading, its plugin's state
//! while that is not ready (the daemon's message says the fix), with "Open
//! Settings, Secrets" under it while the plugin waits for a secret, else the
//! last failed sync of the tool's resource, the filter chips ([`FilterBar`]),
//! and the table of its records ([`ToolTable`]) with what the table says
//! under it while it shows rows. A filter the chips change goes to the
//! table, which reads its first page again under it. A row the person
//! selects shows its record in the right pane
//! ([`ShellState::select_record`]). It
//! reads its tool from the model at every render. In the bottom pane it has
//! a Close button ([`ToolViewEvent::Close`]).
//!
//! On the table, Right and Left move through its rows as in a tree
//! ([`ToolTable::right`], [`ToolTable::left`]): the frame around the table
//! takes them before the kit's table, whose own Right and Left would select
//! a column, and a move to another row selects it as the person's own
//! selection, as Down does. With no row selected they do nothing. The keys
//! read the daemon only as the pointer would: Down, End and Page Down read
//! the next page as scrolling does; a selection that rests on a record that
//! offers a start reads its match once (the right pane's); an expansion
//! reads its children.
//!
//! The table reads its first page when the view is made, and reads again
//! when the data revision of its resource, or of its children's resource,
//! moves (looked at while the model is connected: the plugins a reconnect
//! lists come before it is). When the connection drops, its reads in flight
//! are given up.
//!
//! The bottom pane and the right dock's Tool panel ([`ToolPanel`]) each keep
//! one view per tool id they have shown, while the daemon lists that tool in
//! their place and as the view was built ([`ToolView::shows`]): so at most
//! one per tool listed, each with at most one table. A tool that comes back,
//! or whose view changed, gets a new view.
//!
//! The view paints its whole area from `Region::RightPane` (`card`,
//! `card-foreground`), as the right dock's panes do; the error lines come
//! from the `destructive` token.

use std::collections::HashMap;

use gpui_kit::base::actions::{SelectNextColumn, SelectPrevColumn};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::label::Label;
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    Window,
};
use smithagents_core::plugin::ToolInfo;

use crate::model::Connection;
use crate::plugins_model::PluginsModel;
use crate::shell::TOOL_PANEL;
use crate::shell_state::{RightView, SelectedRecord, ShellState};
use crate::theme_adapter::{region_paint, token_paint, Region};
use crate::tools_vm::{
    placement, plugin_name, plugin_state_text, sync_error_text, tool_label, waits_for_a_secret,
    Placement,
};
use crate::views::filter_bar::{FilterBar, FilterBarEvent};
use crate::views::pane_heading;
use crate::views::settings::open_secrets_button;
use crate::views::tool_table::{note_line, KeyMove, Retry, ToolTable, TOOL_TABLE_ID};

/// Element id of a tool view's frame, which holds its focus.
pub const TOOL_VIEW_ID: &str = "tool-view";
/// Element id of the view's heading, the tool's label.
pub const TOOL_TITLE_ID: &str = "tool-title";
/// Element id of what the view says of its plugin's state (a status).
pub const TOOL_STATE_ID: &str = "tool-state";
/// Element id of what the view says of its resource's last failed sync (a
/// status).
pub const TOOL_SYNC_ERROR_ID: &str = "tool-sync-error";
/// Element id of the "Open Settings, Secrets" button under the state line
/// while the tool's plugin waits for a secret.
pub const TOOL_SECRETS_ID: &str = "tool-secrets";
/// Element id of the Close button (in the bottom pane only).
pub const TOOL_CLOSE_ID: &str = "tool-close";
const CLOSE_LABEL: &str = "Close";

/// What a [`ToolView`] tells the pane it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolViewEvent {
    /// Its Close button was pressed: close the bottom pane.
    Close,
}

/// One tool's view, in the bottom pane or the right dock.
pub struct ToolView {
    state: Entity<ShellState>,
    tool_id: String,
    placement: Placement,
    focus: FocusHandle,
    table: Entity<TableState<ToolTable>>,
    /// The filter chips above the table.
    filter_bar: Entity<FilterBar>,
    /// The data revisions of the table's resource and of its children's
    /// resource when the view last looked.
    seen: (u64, u64),
    /// The model was connected when the view last looked.
    connected: bool,
    _observe: Subscription,
    _observe_table: Subscription,
    _selection: Subscription,
    _filters: Subscription,
}

impl ToolView {
    /// The view of the tool `tool_id` (its full id), drawn where
    /// `placement` says. Its table reads its first page now.
    pub fn new(
        state: Entity<ShellState>,
        tool_id: String,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (delegate, first) = ToolTable::new(&state, &tool_id, cx);
        let (seen, connected) = {
            let model = state.read(cx).model();
            (
                delegate.revisions(model.plugins()),
                model.connection() == Connection::Connected,
            )
        };
        let table = cx.new(|cx| {
            TableState::new(delegate, window, cx)
                .col_movable(false)
                .col_selectable(false)
        });
        if let Some(first) = first {
            table.update(cx, |table, cx| table.delegate_mut().send(vec![first], cx));
        }
        // It reads the model at every render, and what the table says.
        let observe = cx.observe(&state, |this, _, cx| {
            this.follow_state(cx);
            cx.notify();
        });
        let observe_table = cx.observe(&table, |_, _, cx| cx.notify());
        // The table keeps its selection on the record it shows, and a record
        // the person selects is the shell's selected record.
        let selection = cx.subscribe(&table, |this, table, event: &TableEvent, cx| {
            let row = match event {
                TableEvent::SelectRow(row) => Some(*row),
                TableEvent::ClearSelection => None,
                _ => return,
            };
            let (picked, plugin_id) = table.update(cx, |table, _| {
                let table = table.delegate_mut();
                (table.select(row), table.plugin().to_owned())
            });
            if let Some((resource, item)) = picked {
                let record = SelectedRecord {
                    tool_id: this.tool_id.clone(),
                    plugin_id,
                    resource,
                    item,
                };
                this.state
                    .update(cx, |state, cx| state.select_record(record, cx));
            }
        });
        // The one place a changed filter reaches the table: it reads its
        // first page again under it.
        let filter_bar = cx.new(|cx| FilterBar::new(state.clone(), table.clone(), cx));
        let filters = cx.subscribe(&filter_bar, |this, _, event: &FilterBarEvent, cx| {
            let FilterBarEvent::Changed(filter) = event;
            this.table.update(cx, |table, cx| {
                table.delegate_mut().set_filter(filter.clone(), cx)
            });
        });
        Self {
            state,
            tool_id,
            placement,
            focus: cx.focus_handle(),
            table,
            filter_bar,
            seen,
            connected,
            _observe: observe,
            _observe_table: observe_table,
            _selection: selection,
            _filters: filters,
        }
    }

    /// The table's state, for tests (`TableState::dump`, `scroll_to_row`).
    pub fn table(&self) -> &Entity<TableState<ToolTable>> {
        &self.table
    }

    /// Whether this view shows `tool` as the model now lists it: the same
    /// view of the same resources, with the same fields. A pane drops a view
    /// that does not.
    pub(crate) fn shows(&self, tool: &ToolInfo, plugins: &PluginsModel, cx: &App) -> bool {
        tool.id == self.tool_id && self.table.read(cx).delegate().built_for(tool, plugins)
    }

    /// Gives up the table's reads when the connection drops, and has it read
    /// again when its records may have changed, or when the link becomes
    /// usable while the table is failed (it may have been made, and failed,
    /// between the reconnect's load and the link being usable).
    fn follow_state(&mut self, cx: &mut Context<Self>) {
        let (connected, revisions) = {
            let model = self.state.read(cx).model();
            (
                model.connection() == Connection::Connected,
                self.table.read(cx).delegate().revisions(model.plugins()),
            )
        };
        let dropped = self.connected && !connected;
        let reconnected = !self.connected && connected;
        self.connected = connected;
        if dropped {
            self.table
                .update(cx, |table, cx| table.delegate_mut().give_up(cx));
        }
        if !connected {
            return;
        }
        let failed = reconnected && self.table.read(cx).delegate().failed();
        let rows = revisions.0 != self.seen.0 || failed;
        let children = revisions.1 != self.seen.1 || failed;
        self.seen = revisions;
        if rows || children {
            self.table.update(cx, |table, cx| {
                table.delegate_mut().changed(rows, children, cx)
            });
        }
    }

    /// Right (`right`) or Left on the table's selected row: what
    /// [`ToolTable::right`] or [`ToolTable::left`] says, a move to another
    /// row selected as the person's own selection, so the detail follows,
    /// and brought into view only when it is not in view, at the nearest
    /// edge (a child below the bottom comes in at the bottom, its parent
    /// still in view above it). Nothing with no row selected.
    fn row_key(&mut self, right: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let Some(row) = table.selected_row() else {
                return;
            };
            let moved = if right {
                table.delegate_mut().right(row, cx)
            } else {
                table.delegate_mut().left(row, cx)
            };
            tracing::debug!(right, ?moved, "a row key on the table");
            if let KeyMove::Select(to) = moved {
                table.set_selected_row(to, cx);
                table
                    .vertical_scroll_handle
                    .scroll_to_item(to, ScrollStrategy::Nearest);
                cx.notify();
            }
        });
    }
}

impl EventEmitter<ToolViewEvent> for ToolView {}

impl Focusable for ToolView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What a view says, read from the model.
struct Said {
    title: String,
    state: Option<String>,
    sync_error: Option<String>,
    /// The plugin waits for a secret ([`waits_for_a_secret`]).
    waits_for_a_secret: bool,
}

impl ToolView {
    /// What the view says of its tool; `None` while the model does not list
    /// it (the panes then do not draw the view). The resource's last error
    /// is said only while its plugin's state is not: the failure that put a
    /// plugin in a state is most often its last error too, and is said once.
    fn said(&self, cx: &App) -> Option<Said> {
        let plugins = self.state.read(cx).model().plugins();
        let tool = plugins.tool(&self.tool_id)?;
        let name = plugin_name(plugins, &tool.plugin_id);
        let state = plugin_state_text(&name, &tool.state);
        let sync_error = match state {
            Some(_) => None,
            None => plugins
                .resource(&tool.plugin_id, &tool.view.resource)
                .and_then(sync_error_text),
        };
        Some(Said {
            title: tool_label(tool),
            state,
            sync_error,
            waits_for_a_secret: waits_for_a_secret(&tool.state),
        })
    }
}

/// The most lines a status line takes in the right pane, so a long message
/// never hides the table under it.
const STATUS_LINES: usize = 3;

/// One line of what the view says, a status named by its own text (its
/// name keeps the whole text), cut at [`STATUS_LINES`] lines in the right
/// pane. In the bottom pane, which can be 120 px high, it is cut at one
/// line, and its tooltip says all of it.
fn status_line(
    id: &'static str,
    text: String,
    color: Hsla,
    placement: Placement,
) -> impl IntoElement {
    let text = SharedString::from(text);
    let bottom = placement == Placement::Bottom;
    let tooltip = text.clone();
    div()
        .id(id)
        .role(Role::Status)
        .test_support()
        .aria_label(text.clone())
        .flex_none()
        .w_full()
        .px_3()
        .pb_2()
        .text_xs()
        .text_color(color)
        .line_clamp(if bottom { 1 } else { STATUS_LINES })
        .when(bottom, |line| {
            line.tooltip(move |window, cx| {
                let text = tooltip.clone();
                Tooltip::element(move |_, _| Label::new(text.clone())).build(window, cx)
            })
        })
        .child(text)
}

impl Render for ToolView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.state.read(cx).shared_native_theme();
        let (surface, foreground) = region_paint(native.as_deref(), Region::RightPane, cx);
        let destructive = token_paint(native.as_deref(), "destructive", cx);
        let muted = token_paint(native.as_deref(), "muted-foreground", cx);
        let said = self.said(cx);
        let closable = self.placement == Placement::Bottom;
        // What the table says goes under it while it shows rows (a failed
        // refresh, the cap); with none it says it in the table's place.
        let below = {
            let table = self.table.read(cx).delegate();
            table
                .has_rows()
                .then(|| table.note(cx))
                .flatten()
                .map(|text| (text, table.failed()))
        };
        let below = below.map(|(text, failed)| {
            let retry = failed.then(|| {
                Box::new(cx.listener(|this: &mut Self, _, _, cx| {
                    this.table
                        .update(cx, |table, cx| table.delegate_mut().retry(cx))
                })) as Retry
            });
            let color = if failed { destructive } else { muted };
            div()
                .flex_none()
                .w_full()
                .px_3()
                .py_2()
                .child(note_line(text, color, retry))
        });
        v_flex()
            .id(TOOL_VIEW_ID)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .bg(surface)
            .text_color(foreground)
            .when_some(said, |this, said| {
                let table_name = SharedString::from(said.title.clone());
                this.child(
                    h_flex()
                        .flex_none()
                        .w_full()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .items_center()
                        .child(
                            pane_heading(TOOL_TITLE_ID, said.title, foreground)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .when(closable, |row| {
                            row.child(
                                Button::new(TOOL_CLOSE_ID)
                                    .label(CLOSE_LABEL)
                                    .ghost()
                                    .small()
                                    .accessibility_label(CLOSE_LABEL)
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        tracing::debug!(source = "tool view", "close");
                                        cx.emit(ToolViewEvent::Close)
                                    })),
                            )
                        }),
                )
                .when_some(said.state, |this, text| {
                    this.child(status_line(TOOL_STATE_ID, text, foreground, self.placement))
                })
                .when(said.waits_for_a_secret, |this| {
                    this.child(
                        h_flex()
                            .flex_none()
                            .px_3()
                            .pb_2()
                            .child(open_secrets_button(TOOL_SECRETS_ID, &self.state)),
                    )
                })
                .when_some(said.sync_error, |this, text| {
                    this.child(status_line(
                        TOOL_SYNC_ERROR_ID,
                        text,
                        destructive,
                        self.placement,
                    ))
                })
                .child(self.filter_bar.clone())
                .child(
                    div()
                        .id(TOOL_TABLE_ID)
                        .test_support()
                        // Before the kit's table, which is inside: its own
                        // Right and Left select a column, even with column
                        // selection off. They stop here.
                        .capture_action(cx.listener(|this, _: &SelectNextColumn, _, cx| {
                            cx.stop_propagation();
                            this.row_key(true, cx);
                        }))
                        .capture_action(cx.listener(|this, _: &SelectPrevColumn, _, cx| {
                            cx.stop_propagation();
                            this.row_key(false, cx);
                        }))
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .px_3()
                        .when(below.is_none(), |frame| frame.pb_2())
                        .child(
                            DataTable::new(&self.table)
                                .small()
                                .accessibility_label(table_name),
                        ),
                )
                .children(below)
            })
    }
}

/// Drops from `views` (by tool id) each view whose tool the model no longer
/// lists `at` that place, or no longer as its view was built, with its
/// table and the reads it waits for.
pub(crate) fn prune_views<V>(
    views: &mut HashMap<String, V>,
    view: impl Fn(&V) -> &Entity<ToolView>,
    at: Placement,
    state: &Entity<ShellState>,
    cx: &App,
) {
    let plugins = state.read(cx).model().plugins();
    let before = views.len();
    views.retain(|id, kept| {
        plugins.tool(id).is_some_and(|tool| {
            placement(tool) == at && view(kept).read(cx).shows(tool, plugins, cx)
        })
    });
    if views.len() < before {
        tracing::debug!(
            ?at,
            dropped = before - views.len(),
            "tool views the daemon no longer lists as they were"
        );
    }
}

/// The right dock's Tool panel: it shows the right-placed tool the state's
/// [`ShellState::right_view`] names, through a [`ToolView`] of its own for
/// each tool id it has shown and the model still lists. It is visible, and
/// the rail's built-in panes are not, while the right view is a tool.
pub(crate) struct ToolPanel {
    state: Entity<ShellState>,
    views: HashMap<String, Entity<ToolView>>,
    focus: FocusHandle,
    _observe: Subscription,
}

impl ToolPanel {
    pub(crate) fn new(state: Entity<ShellState>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&state, |panel, state, cx| {
            prune_views(&mut panel.views, |view| view, Placement::Right, &state, cx);
            cx.notify();
        });
        Self {
            state,
            views: HashMap::new(),
            focus: cx.focus_handle(),
            _observe: observe,
        }
    }

    /// The view of the tool `id`, if the panel keeps one.
    pub(crate) fn existing(&self, id: &str) -> Option<Entity<ToolView>> {
        self.views.get(id).cloned()
    }

    /// The view of the tool `id`, made the first time it is shown.
    pub(crate) fn view(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ToolView> {
        if let Some(view) = self.views.get(id) {
            return view.clone();
        }
        let state = self.state.clone();
        let view = cx.new(|cx| ToolView::new(state, id.to_owned(), Placement::Right, window, cx));
        self.views.insert(id.to_owned(), view.clone());
        view
    }
}

impl BasePanel for ToolPanel {
    fn panel_name(&self) -> &'static str {
        TOOL_PANEL
    }

    /// Drawn only while the right view is a tool, so the dock's group has
    /// one visible panel and draws no tab bar.
    fn visible(&self, cx: &App) -> bool {
        matches!(self.state.read(cx).right_view(), RightView::Tool(_))
    }

    /// The dock is locked to the shell's layout; its panels never close.
    fn closable(&self, _: &App) -> bool {
        false
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for ToolPanel {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(TOOL_PANEL.into())
    }

    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        TOOL_PANEL
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }

    /// The tool's view draws its own heading.
    fn title_bar(&self, _: &App) -> bool {
        false
    }
}

impl EventEmitter<PanelEvent> for ToolPanel {}

impl Focusable for ToolPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ToolPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = match self.state.read(cx).right_view() {
            RightView::Tool(id) => Some(self.view(&id, window, cx)),
            RightView::Entry(_) | RightView::Record => None,
        };
        div()
            .id(TOOL_PANEL)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .children(view)
    }
}
