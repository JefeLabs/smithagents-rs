//! A plugin tool's view ([`ToolView`]): its heading, its plugin's state
//! while that is not ready (the daemon's message says the fix), and the
//! last failed sync of the tool's resource. It reads its tool from the
//! model at every render and asks the daemon nothing; the table of its
//! records comes later. In the bottom pane it has a Close button
//! ([`ToolViewEvent::Close`]).
//!
//! The bottom pane and the right dock's Tool panel ([`ToolPanel`]) each keep
//! one view per tool id they have shown, while the shell lives.
//!
//! The view paints its whole area from `Region::RightPane` (`card`,
//! `card-foreground`), as the right dock's panes do; the error line comes
//! from the `destructive` token.

use std::collections::HashMap;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::{h_flex, v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};

use crate::shell::TOOL_PANEL;
use crate::shell_state::{RightView, ShellState};
use crate::theme_adapter::{region_paint, token_paint, Region};
use crate::tools_vm::{
    plugin_state_text, shown_text, sync_error_text, tool_label, Placement, MAX_SHOWN_LABEL_CHARS,
};
use crate::views::pane_heading;

/// Element id of a tool view's frame, which holds its focus.
pub const TOOL_VIEW_ID: &str = "tool-view";
/// Element id of the view's heading, the tool's label.
pub const TOOL_TITLE_ID: &str = "tool-title";
/// Element id of what the view says of its plugin's state (a status).
pub const TOOL_STATE_ID: &str = "tool-state";
/// Element id of what the view says of its resource's last failed sync (a
/// status).
pub const TOOL_SYNC_ERROR_ID: &str = "tool-sync-error";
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
    _observe: Subscription,
}

impl ToolView {
    /// The view of the tool `tool_id` (its full id), drawn where
    /// `placement` says.
    pub fn new(
        state: Entity<ShellState>,
        tool_id: String,
        placement: Placement,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // It reads the model at every render.
        let observe = cx.observe(&state, |_, _, cx| cx.notify());
        Self {
            state,
            tool_id,
            placement,
            focus: cx.focus_handle(),
            _observe: observe,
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
}

impl ToolView {
    /// What the view says of its tool; `None` while the model does not list
    /// it (the panes then do not draw the view).
    fn said(&self, cx: &App) -> Option<Said> {
        let plugins = self.state.read(cx).model().plugins();
        let tool = plugins.tool(&self.tool_id)?;
        let name = plugins
            .plugin(&tool.plugin_id)
            .map(|plugin| plugin.name.as_str())
            .filter(|name| !shown_text(name, MAX_SHOWN_LABEL_CHARS).is_empty())
            .unwrap_or(&tool.plugin_id);
        Some(Said {
            title: tool_label(tool),
            state: plugin_state_text(name, &tool.state),
            sync_error: plugins
                .resource(&tool.plugin_id, &tool.view.resource)
                .and_then(sync_error_text),
        })
    }
}

/// One line of what the view says, a status named by its own text.
fn status_line(id: &'static str, text: String, color: Hsla) -> impl IntoElement {
    let text = SharedString::from(text);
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
        .child(text)
}

impl Render for ToolView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.state.read(cx).shared_native_theme();
        let (surface, foreground) = region_paint(native.as_deref(), Region::RightPane, cx);
        let destructive = token_paint(native.as_deref(), "destructive", cx);
        let said = self.said(cx);
        let closable = self.placement == Placement::Bottom;
        v_flex()
            .id(TOOL_VIEW_ID)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .bg(surface)
            .text_color(foreground)
            .when_some(said, |this, said| {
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
                    this.child(status_line(TOOL_STATE_ID, text, foreground))
                })
                .when_some(said.sync_error, |this, text| {
                    this.child(status_line(TOOL_SYNC_ERROR_ID, text, destructive))
                })
            })
    }
}

/// The right dock's Tool panel: it shows the right-placed tool the state's
/// [`ShellState::right_view`] names, through a [`ToolView`] of its own for
/// each tool id it has shown. It is visible, and the rail's built-in panes
/// are not, while the right view is a tool.
pub(crate) struct ToolPanel {
    state: Entity<ShellState>,
    views: HashMap<String, Entity<ToolView>>,
    focus: FocusHandle,
    _observe: Subscription,
}

impl ToolPanel {
    pub(crate) fn new(state: Entity<ShellState>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&state, |_, _, cx| cx.notify());
        Self {
            state,
            views: HashMap::new(),
            focus: cx.focus_handle(),
            _observe: observe,
        }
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
            RightView::Entry(_) => None,
        };
        div()
            .id(TOOL_PANEL)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .children(view)
    }
}
