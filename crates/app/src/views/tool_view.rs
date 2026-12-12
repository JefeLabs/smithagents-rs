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
//! **Actions.** Under the heading, the toolbar offers the plugin's actions for
//! the view's resource, then its own ([`toolbar_actions`]). While the
//! view's resource has an action of scope `selection`, the records have marks
//! ([`ToolTable::set_marks_offered`]), Space on the table's selected row
//! toggles its mark, and while a record is marked a bar between the filter
//! chips and the table says how many and offers those actions for the
//! records marked, in the table's order ([`selection_actions`]). Every press
//! goes through the view's [`ActionStarter`], as a record's detail does: a
//! local action asks first and names the records. A press acts only on what
//! was drawn: when the marks or the plugin's actions changed since, it does
//! nothing. The marks are cleared once the runs exist; a question that was
//! cancelled keeps them.
//!
//! **Fields.** While the shell is connected, has vocabulary commands and
//! holds the view's resource, the heading offers `Edit fields…` before
//! Close: it opens the fields sheet for that resource
//! ([`crate::views::fields_sheet`]). The press reads the same conditions at
//! once and opens nothing when they no longer hold.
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
//! or whose view changed, gets a new view; new fields of its resources are
//! taken in place ([`ToolTable::take_fields`]).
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
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    Render, Role, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window,
};
use smithagents_core::action::ActionInfo;
use smithagents_core::plugin::{ResourceStatus, ToolInfo};

use crate::actions_vm::{
    button_label, selection_actions, selection_count_text, toolbar_actions, Offer, CLEAR_LABEL,
};
use crate::fields_vm::{FieldsRequest, EDIT_FIELDS_LABEL};
use crate::model::Connection;
use crate::monitor_form_vm::draft_from_filter;
use crate::shell::TOOL_PANEL;
use crate::shell_state::{PluginsState, RightView, SelectedRecord, ShellServices};
use crate::theme_adapter::{region_paint, region_token_paint, Region};
use crate::tools_vm::{
    placement, plugin_name, plugin_state_text, sync_error_text, tool_label, waits_for_a_secret,
    Placement,
};
use crate::views::action_start::{ActionStarter, StarterEvent};
use crate::views::filter_bar::{FilterBar, FilterBarEvent};
use crate::views::pane_heading;
use crate::views::settings::open_secrets_button;
use crate::views::tool_table::{
    note_line, say_selection_full, KeyMove, MarkOutcome, Retry, ToolTable, TOOL_TABLE_ID,
};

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
/// Element id of the `Edit fields…` button in the heading, before Close.
pub const TOOL_EDIT_FIELDS_ID: &str = "tool-edit-fields";
/// Element id of the toolbar's row of buttons.
pub const TOOL_ACTIONS_ID: &str = "tool-actions";
/// Element id of the toolbar's "Save this filter as a monitor…" button.
pub const SAVE_AS_MONITOR_ID: &str = "tool-save-as-monitor";
/// The button's label (the design's words).
const SAVE_AS_MONITOR_LABEL: &str = "Save this filter as a monitor…";
/// Element id of the selection bar, drawn while a record is marked.
pub const TOOL_SELECTION_ID: &str = "tool-selection";
/// Element id of how many records are marked (a status).
pub const TOOL_SELECTION_COUNT_ID: &str = "tool-selection-count";
/// Element id of the button that unmarks every record.
pub const TOOL_SELECTION_CLEAR_ID: &str = "tool-selection-clear";

/// The toolbar's button for the action `action`: `tool-action-<action id>`.
pub fn tool_action_id(action: &str) -> ElementId {
    ElementId::Name(format!("tool-action-{action}").into())
}

/// The selection bar's button for the action `action`:
/// `selection-action-<action id>`.
pub fn selection_action_id(action: &str) -> ElementId {
    ElementId::Name(format!("selection-action-{action}").into())
}

/// What a [`ToolView`] tells the pane it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolViewEvent {
    /// Its Close button was pressed: close the bottom pane.
    Close,
}

/// One tool's view, in the bottom pane or the right dock.
pub struct ToolView {
    services: ShellServices,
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
    /// Starts the plugin's actions this view offers, one at a time.
    starter: Entity<ActionStarter>,
    /// A focus handle for each action's button (the kit gives the focus back
    /// to it when a question closes), by the row it is in and its id.
    action_focus: HashMap<(Row, String), FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

/// A row of action buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Row {
    Toolbar,
    Selection,
}

impl ToolView {
    /// The view of the tool `tool_id` (its full id), drawn where
    /// `placement` says. Its table reads its first page now.
    pub fn new(
        services: ShellServices,
        tool_id: String,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (delegate, first) = ToolTable::new(&services, &tool_id, cx);
        let seen = delegate.revisions(services.plugins.read(cx).plugins());
        let connected = services.connection.read(cx).connection() == Connection::Connected;
        let table = cx.new(|cx| {
            TableState::new(delegate, window, cx)
                .col_movable(false)
                .col_selectable(false)
        });
        if let Some(first) = first {
            table.update(cx, |table, cx| table.delegate_mut().send(vec![first], cx));
        }
        // It reads the model at every render, and what the table says.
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
                this.services
                    .plugins
                    .update(cx, |plugins, cx| plugins.select_record(record, cx));
            }
        });
        // The one place a changed filter reaches the table: it reads its
        // first page again under it.
        let filter_bar = cx.new(|cx| FilterBar::new(services.clone(), table.clone(), cx));
        let filters = cx.subscribe(&filter_bar, |this, _, event: &FilterBarEvent, cx| {
            let FilterBarEvent::Changed(filter) = event;
            this.table.update(cx, |table, cx| {
                table.delegate_mut().set_filter(filter.clone(), cx)
            });
        });
        let starter = cx.new({
            let services = services.clone();
            |cx| ActionStarter::new(services, cx)
        });
        let subscriptions = vec![
            cx.observe(&services.plugins, |this, _, cx| {
                this.follow_state(cx);
                cx.notify();
            }),
            cx.observe(&services.connection, |this, _, cx| {
                this.follow_state(cx);
                cx.notify();
            }),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&table, |_, _, cx| cx.notify()),
            selection,
            filters,
            cx.observe(&starter, |_, _, cx| cx.notify()),
            cx.subscribe(&starter, |this, _, event: &StarterEvent, cx| {
                let StarterEvent::Started = event;
                this.table
                    .update(cx, |table, cx| table.delegate_mut().clear_marks(cx));
            }),
        ];
        let mut view = Self {
            services,
            tool_id,
            placement,
            focus: cx.focus_handle(),
            table,
            filter_bar,
            seen,
            connected,
            starter,
            action_focus: HashMap::new(),
            _subscriptions: subscriptions,
        };
        view.offer_marks(cx);
        view
    }

    /// The marks are offered while the view's resource has an action that
    /// takes a selection.
    fn offer_marks(&mut self, cx: &mut Context<Self>) {
        let offered = {
            let table = self.table.read(cx).delegate();
            self.services
                .plugins
                .read(cx)
                .plugins()
                .plugin(table.plugin())
                .is_some_and(|plugin| !selection_actions(plugin, &table.view().resource).is_empty())
        };
        self.table.update(cx, |table, cx| {
            table.delegate_mut().set_marks_offered(offered, cx)
        });
    }

    /// The table's state, for tests (`TableState::dump`, `scroll_to_row`).
    pub fn table(&self) -> &Entity<TableState<ToolTable>> {
        &self.table
    }

    /// Whether this view shows `tool` as the model now lists it: the same
    /// view of the same plugin. New fields do not make another view. A pane
    /// drops a view that does not.
    pub(crate) fn shows(&self, tool: &ToolInfo, cx: &App) -> bool {
        tool.id == self.tool_id && self.table.read(cx).delegate().built_for(tool)
    }

    /// Gives its table the new fields its resources have in the model, which
    /// reads the rows again; whether it did.
    fn take_new_fields(&mut self, cx: &mut Context<Self>) -> bool {
        let new = self
            .table
            .read(cx)
            .delegate()
            .new_fields(self.services.plugins.read(cx).plugins());
        let Some((fields, child_fields)) = new else {
            return false;
        };
        self.table.update(cx, |table, cx| {
            table.delegate_mut().take_fields(fields, child_fields, cx)
        });
        true
    }

    /// Gives up the table's reads when the connection drops, and has it read
    /// again when its records may have changed, or when the link becomes
    /// usable while the table is failed (it may have been made, and failed,
    /// between the reconnect's load and the link being usable). New fields
    /// are taken only while connected, so the page the table holds keeps the
    /// columns it was read for during an outage; the wake that finds the
    /// connection back takes them, and that read is the wake's own: the
    /// revisions read nothing more. A read the table could not send for want
    /// of a link is sent first, at the wake that finds one.
    fn follow_state(&mut self, cx: &mut Context<Self>) {
        self.offer_marks(cx);
        let connected = self.services.connection.read(cx).connection() == Connection::Connected;
        let sent = connected
            && self
                .table
                .update(cx, |table, cx| table.delegate_mut().send_unsent(cx));
        let took = connected && self.take_new_fields(cx);
        let took = took || sent;
        let revisions = self
            .table
            .read(cx)
            .delegate()
            .revisions(self.services.plugins.read(cx).plugins());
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
        if took {
            self.seen = revisions;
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

impl ToolView {
    /// The id of the plugin that declares this view's tool, and its resource.
    fn plugin_and_resource(&self, cx: &App) -> (String, String) {
        let table = self.table.read(cx).delegate();
        (table.plugin().to_owned(), table.view().resource.clone())
    }

    /// The toolbar's row of buttons; `None` when the plugin offers none.
    /// Each button is off while a start waits.
    fn toolbar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let busy = self.starter.read(cx).busy();
        let (plugin_id, resource) = self.plugin_and_resource(cx);
        let actions: Vec<ActionInfo> = self
            .services
            .plugins
            .read(cx)
            .plugins()
            .plugin(&plugin_id)
            .map(|plugin| {
                toolbar_actions(plugin, &resource)
                    .into_iter()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        self.action_focus
            .retain(|(row, id), _| *row != Row::Toolbar || actions.iter().any(|a| a.id == *id));
        let save = self.save_as_monitor_offered(cx);
        if actions.is_empty() && !save {
            return None;
        }
        let mut buttons: Vec<AnyElement> = actions
            .into_iter()
            .map(|action| {
                let handle = self
                    .action_focus
                    .entry((Row::Toolbar, action.id.clone()))
                    .or_insert_with(|| cx.focus_handle())
                    .clone();
                Button::new(tool_action_id(&action.id))
                    .label(button_label(&action))
                    .outline()
                    .small()
                    .track_focus(&handle)
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.press_toolbar(&action, &handle, window, cx)
                    }))
                    .into_any_element()
            })
            .collect();
        if save {
            buttons.push(self.save_as_monitor_button(cx));
        }
        Some(
            h_flex()
                .id(TOOL_ACTIONS_ID)
                .test_support()
                .flex_none()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap_2()
                .px_3()
                .pb_2()
                .children(buttons)
                .into_any_element(),
        )
    }

    /// Whether "Save this filter as a monitor…" is offered: the shell has
    /// monitor commands and is connected, and the model holds the view's
    /// resource. A plugin that is not ready still offers it: the daemon
    /// judges the monitor.
    fn save_as_monitor_offered(&self, cx: &App) -> bool {
        self.save_as_monitor_resource(cx).is_some()
    }

    /// The model's resource the button saves a monitor over: `Some` only
    /// while the button is offered. The offer and the press read it once.
    fn save_as_monitor_resource<'a>(&self, cx: &'a App) -> Option<&'a ResourceStatus> {
        let conn = self.services.connection.read(cx);
        if conn.connection() != Connection::Connected || conn.monitor_commands().is_none() {
            return None;
        }
        let (plugin_id, resource) = self.plugin_and_resource(cx);
        self.services
            .plugins
            .read(cx)
            .plugins()
            .resource(&plugin_id, &resource)
    }

    fn save_as_monitor_button(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new(SAVE_AS_MONITOR_ID)
            .label(SAVE_AS_MONITOR_LABEL)
            .outline()
            .small()
            .on_click(cx.listener(|this, _, window, cx| this.save_as_monitor(window, cx)))
            .into_any_element()
    }

    /// Opens the monitor sheet for the filter the table holds now, read with
    /// the model at the press: nothing is sent, and nothing opens when the
    /// shell can no longer save (not connected, no commands, the resource
    /// gone).
    fn save_as_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = {
            let Some(resource) = self.save_as_monitor_resource(cx) else {
                tracing::debug!("the monitor button was pressed after it was no longer offered");
                return;
            };
            let table = self.table.read(cx).delegate();
            let plugins = self.services.plugins.read(cx).plugins();
            draft_from_filter(
                table.plugin(),
                &plugin_name(plugins, table.plugin()),
                table.view(),
                &resource.label,
                &resource.fields,
                table.filter(),
            )
        };
        crate::views::monitor_sheet::open(self.services.clone(), draft, window, cx);
    }

    /// The model's resource the `Edit fields…` button opens the fields sheet
    /// for: `Some` only while the button is offered, which is while the shell
    /// is connected, has vocabulary commands and holds the view's resource.
    /// The offer and the press read it once.
    fn fields_resource<'a>(&self, cx: &'a App) -> Option<&'a ResourceStatus> {
        let conn = self.services.connection.read(cx);
        if conn.connection() != Connection::Connected || conn.vocabulary_commands().is_none() {
            return None;
        }
        let (plugin_id, resource) = self.plugin_and_resource(cx);
        self.services
            .plugins
            .read(cx)
            .plugins()
            .resource(&plugin_id, &resource)
    }

    /// The `Edit fields…` button, in the heading row.
    fn edit_fields_button(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new(TOOL_EDIT_FIELDS_ID)
            .label(EDIT_FIELDS_LABEL)
            .ghost()
            .small()
            .accessibility_label(EDIT_FIELDS_LABEL)
            .on_click(cx.listener(|this, _, window, cx| this.edit_fields(window, cx)))
            .into_any_element()
    }

    /// Opens the fields sheet for the view's resource, named as the model
    /// holds it at the press; nothing opens when the button is no longer
    /// offered.
    fn edit_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let request = {
            let Some(resource) = self.fields_resource(cx) else {
                tracing::debug!("the fields button was pressed after it was no longer offered");
                return;
            };
            let (plugin, resource_kind) = self.plugin_and_resource(cx);
            FieldsRequest {
                plugin_name: plugin_name(self.services.plugins.read(cx).plugins(), &plugin),
                plugin,
                resource: resource_kind,
                resource_label: resource.label.clone(),
            }
        };
        crate::views::fields_sheet::open(self.services.clone(), request, window, cx);
    }

    /// A toolbar button, drawn for `action`, pressed: nothing unless the
    /// plugin still offers that very action there; otherwise the starter
    /// begins it. An action of scope `resource` applies to the view's
    /// resource, the plugin's own to none; neither applies to a record.
    fn press_toolbar(
        &mut self,
        action: &ActionInfo,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (plugin_id, resource) = self.plugin_and_resource(cx);
        let still = self
            .services
            .plugins
            .read(cx)
            .plugins()
            .plugin(&plugin_id)
            .is_some_and(|plugin| {
                toolbar_actions(plugin, &resource)
                    .into_iter()
                    .any(|offered| offered == action)
            });
        if !still {
            tracing::debug!(
                "the plugin's actions changed since the button was drawn; nothing started"
            );
            return;
        }
        let offer = Offer {
            plugin_id,
            resource: action.applies_to.is_some().then_some(resource),
            action: action.clone(),
            targets: Vec::new(),
        };
        focus.focus(window, cx);
        self.starter
            .update(cx, |starter, cx| starter.begin(offer, window, cx));
    }

    /// The selection bar: how many records are marked, a button for each
    /// action that takes a selection, and `Clear`; `None` while no record is
    /// marked. Each button is off while a start waits.
    fn selection_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let marked: Vec<String> = self
            .table
            .read(cx)
            .delegate()
            .marked()
            .into_iter()
            .map(|target| target.id)
            .collect();
        if marked.is_empty() {
            return None;
        }
        let busy = self.starter.read(cx).busy();
        let (plugin_id, resource) = self.plugin_and_resource(cx);
        let actions: Vec<ActionInfo> = self
            .services
            .plugins
            .read(cx)
            .plugins()
            .plugin(&plugin_id)
            .map(|plugin| {
                selection_actions(plugin, &resource)
                    .into_iter()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        self.action_focus
            .retain(|(row, id), _| *row != Row::Selection || actions.iter().any(|a| a.id == *id));
        let count = SharedString::from(selection_count_text(marked.len()));
        let buttons: Vec<AnyElement> = actions
            .into_iter()
            .map(|action| {
                let handle = self
                    .action_focus
                    .entry((Row::Selection, action.id.clone()))
                    .or_insert_with(|| cx.focus_handle())
                    .clone();
                let drawn = marked.clone();
                Button::new(selection_action_id(&action.id))
                    .label(button_label(&action))
                    .outline()
                    .small()
                    .track_focus(&handle)
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.press_selection(&action, &drawn, &handle, window, cx)
                    }))
                    .into_any_element()
            })
            .collect();
        Some(
            h_flex()
                .id(TOOL_SELECTION_ID)
                .test_support()
                .flex_none()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px_3()
                .pb_2()
                .child(
                    div()
                        .id(TOOL_SELECTION_COUNT_ID)
                        .role(Role::Status)
                        .test_support()
                        .aria_label(count.clone())
                        .text_xs()
                        .child(count),
                )
                .children(buttons)
                .child(
                    Button::new(TOOL_SELECTION_CLEAR_ID)
                        .label(CLEAR_LABEL)
                        .ghost()
                        .small()
                        .accessibility_label(CLEAR_LABEL)
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.table
                                .update(cx, |table, cx| table.delegate_mut().clear_marks(cx))
                        })),
                )
                .into_any_element(),
        )
    }

    /// A selection bar's button, drawn for `action` and the records `drawn`
    /// (ids, in the table's order), pressed: nothing unless exactly those
    /// records are still marked and the plugin still offers that very
    /// action for them (a press never acts on a record the person did not
    /// see marked); otherwise the starter begins it with the records as
    /// they are marked.
    fn press_selection(
        &mut self,
        action: &ActionInfo,
        drawn: &[String],
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (plugin_id, resource) = self.plugin_and_resource(cx);
        let targets = self.table.read(cx).delegate().marked();
        let same = targets.len() == drawn.len()
            && targets
                .iter()
                .zip(drawn)
                .all(|(target, id)| target.id == *id);
        let still = self
            .services
            .plugins
            .read(cx)
            .plugins()
            .plugin(&plugin_id)
            .is_some_and(|plugin| {
                selection_actions(plugin, &resource)
                    .into_iter()
                    .any(|offered| offered == action)
            });
        if targets.is_empty() || !same || !still {
            tracing::debug!(
                "the marks or the plugin's actions changed since the button was drawn; nothing started"
            );
            return;
        }
        let offer = Offer {
            plugin_id,
            resource: Some(resource),
            action: action.clone(),
            targets,
        };
        focus.focus(window, cx);
        self.starter
            .update(cx, |starter, cx| starter.begin(offer, window, cx));
    }

    /// Space on the table's selected row toggles its mark. A fifty-first
    /// mark is said. It takes the key only while the table has the focus and
    /// a record row is selected; no other key, and no modifier. Nothing
    /// focusable sits inside the table, so `contains_focused` is the table.
    fn table_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "space" || event.keystroke.modifiers.modified() {
            return;
        }
        if !self
            .table
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
        {
            return;
        }
        let outcome = self.table.update(cx, |table, cx| {
            let row = table.selected_row()?;
            Some(table.delegate_mut().toggle_mark(row, cx))
        });
        match outcome {
            None | Some(MarkOutcome::NotARecord) => {}
            Some(MarkOutcome::Full) => {
                cx.stop_propagation();
                say_selection_full(window, cx);
            }
            Some(MarkOutcome::Marked | MarkOutcome::Unmarked) => cx.stop_propagation(),
        }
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
        let plugins_state = self.services.plugins.read(cx);
        let plugins = plugins_state.plugins();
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
        let native = self.services.appearance.read(cx).native_theme();
        let (surface, foreground) = region_paint(native, Region::RightPane, cx);
        let destructive = region_token_paint(native, Region::RightPane, "destructive", cx);
        let muted = region_token_paint(native, Region::RightPane, "muted-foreground", cx);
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
        let toolbar = self.toolbar(cx);
        let selection_bar = self.selection_bar(cx);
        let edit_fields = self
            .fields_resource(cx)
            .is_some()
            .then(|| self.edit_fields_button(cx));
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
                        .children(edit_fields)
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
                .children(toolbar)
                .when_some(said.state, |this, text| {
                    this.child(status_line(TOOL_STATE_ID, text, foreground, self.placement))
                })
                .when(said.waits_for_a_secret, |this| {
                    this.child(
                        h_flex()
                            .flex_none()
                            .px_3()
                            .pb_2()
                            .child(open_secrets_button(TOOL_SECRETS_ID, &self.services.chrome)),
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
                .children(selection_bar)
                .child(
                    div()
                        .id(TOOL_TABLE_ID)
                        .test_support()
                        // Space marks the selected row; the kit binds none.
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            this.table_key(event, window, cx)
                        }))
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
    plugins_state: &Entity<PluginsState>,
    cx: &App,
) {
    let plugins = plugins_state.read(cx).plugins();
    let before = views.len();
    views.retain(|id, kept| {
        plugins
            .tool(id)
            .is_some_and(|tool| placement(tool) == at && view(kept).read(cx).shows(tool, cx))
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
/// [`ChromeState::right_view`] names, through a [`ToolView`] of its own for
/// each tool id it has shown and the model still lists. It is visible, and
/// the rail's built-in panes are not, while the right view is a tool.
pub(crate) struct ToolPanel {
    services: ShellServices,
    views: HashMap<String, Entity<ToolView>>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl ToolPanel {
    pub(crate) fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&services.plugins, |panel, plugins, cx| {
                prune_views(
                    &mut panel.views,
                    |view| view,
                    Placement::Right,
                    &plugins,
                    cx,
                );
                cx.notify();
            }),
            cx.observe(&services.chrome, |_, _, cx| cx.notify()),
        ];
        Self {
            services,
            views: HashMap::new(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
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
        let services = self.services.clone();
        let view =
            cx.new(|cx| ToolView::new(services, id.to_owned(), Placement::Right, window, cx));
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
        matches!(
            self.services.chrome.read(cx).right_view(cx),
            RightView::Tool(_)
        )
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
        let view = match self.services.chrome.read(cx).right_view(cx) {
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
