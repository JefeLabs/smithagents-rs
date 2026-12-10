//! The bottom pane: a bottom-placed tool's view, below the dock area and
//! between the left pane and the rail, so it runs under the center and the
//! right pane. It is the shell's own flex child, not a dock: gpui-base draws
//! a dock area's bottom dock inside the center's column, between the side
//! docks. Its top edge resizes it; the shell follows the drag
//! ([`BottomPaneResize`]) and draws it at its height fitted to the window
//! ([`bottom_pane_extent`](crate::layout_store::bottom_pane_extent)).
//!
//! [`BottomPane`] keeps one [`ToolView`] per tool id the pane has shown
//! while the daemon lists that tool in the bottom pane, as its view was
//! built, and passes on their Close.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::HandleEdge;
use gpui_kit::component::resize_handle;
use gpui_kit::{
    div, AnyView, App, AppContext as _, Axis, Context, Empty, Entity, EventEmitter, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Styled as _,
    Subscription, TestSupportExt as _, Window,
};

use crate::shell_state::ShellServices;
use crate::tools_vm::Placement;
use crate::views::tool_view::{prune_views, ToolView, ToolViewEvent};

/// Element id of the bottom pane's frame.
pub const BOTTOM_PANE_ID: &str = "bottom-pane";
/// Element id of the bottom pane's resize handle, along its top edge.
pub const BOTTOM_PANE_RESIZE_ID: &str = "bottom-pane-resize";

/// The drag payload of the bottom pane's resize handle; draws nothing.
#[derive(Clone)]
pub(crate) struct BottomPaneResize;

impl Render for BottomPaneResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The bottom pane's tool views, by tool id. A view's
/// [`ToolViewEvent::Close`] is emitted as the pane's own.
pub(crate) struct BottomPane {
    services: ShellServices,
    views: HashMap<String, (Entity<ToolView>, Subscription)>,
    /// Drops the views of the tools no longer listed here.
    _prune: Subscription,
}

impl BottomPane {
    pub(crate) fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let prune = cx.observe(&services.plugins, |pane, plugins, cx| {
            prune_views(
                &mut pane.views,
                |(view, _)| view,
                Placement::Bottom,
                &plugins,
                cx,
            );
        });
        Self {
            services,
            views: HashMap::new(),
            _prune: prune,
        }
    }

    /// The view of the tool `id`, made the first time it is shown (and
    /// again after it was dropped).
    pub(crate) fn view(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ToolView> {
        if let Some((view, _)) = self.views.get(id) {
            return view.clone();
        }
        let services = self.services.clone();
        let view =
            cx.new(|cx| ToolView::new(services, id.to_owned(), Placement::Bottom, window, cx));
        let close = cx.subscribe(&view, |_, _, event: &ToolViewEvent, cx| cx.emit(*event));
        self.views.insert(id.to_owned(), (view.clone(), close));
        view
    }

    /// The view of the tool `id`, if the pane keeps one.
    pub(crate) fn existing(&self, id: &str) -> Option<Entity<ToolView>> {
        self.views.get(id).map(|(view, _)| view.clone())
    }

    /// Whether the focus is inside one of its views.
    pub(crate) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.views
            .values()
            .any(|(view, _)| view.read(cx).focus_handle(cx).contains_focused(window, cx))
    }
}

impl EventEmitter<ToolViewEvent> for BottomPane {}

/// The pane as the shell draws it: `view`, `height` high across the width
/// it is given, with the resize handle along its top edge. No line divides it
/// from the center: the handle keeps its hit area and cursor and paints nothing.
pub(crate) fn bottom_pane(view: AnyView, height: Pixels) -> impl IntoElement {
    div()
        .id(BOTTOM_PANE_ID)
        .test_support()
        .relative()
        .flex_none()
        .w_full()
        .h(height)
        .overflow_hidden()
        .child(view)
        .child(
            resize_handle(BOTTOM_PANE_RESIZE_ID, Axis::Vertical)
                .inside(HandleEdge::Leading)
                .with_appearance(Rc::new(|_, _, _| Some(div().into_any_element())))
                .on_drag(BottomPaneResize, |drag, _, _, cx| {
                    cx.stop_propagation();
                    cx.new(|_| drag.clone())
                }),
        )
}
