//! The dock skin the shell wears: gpui-component's own, except that the right
//! dock's resize edge draws no line.
//!
//! The skin draws every dock's resize handle itself, with a hairline in the
//! border color at rest and a pill on hover, and offers no setting to turn
//! either off for a side dock. So this wraps it: each hook goes to the skin,
//! and the right dock gets a strip of its own surface over the handle. The
//! handle's hit area, cursor and drag are untouched (the strip has no mouse
//! handlers), and the strip is as thick as the hover pill, so neither shows.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::{ResizeHandleContext, ResizeHandleRenderer};
use gpui_kit::component::dock::{
    BasePanelView, DockAreaRenderer, DockContext, DockPlacement, DockSkin, NodeId, PanelState,
    TabGroupRenderer,
};
use gpui_kit::{
    div, px, AnyElement, App, Axis, Div, Hsla, IntoElement, ParentElement as _, Pixels, Stateful,
    Styled as _, Window,
};

/// How thick the strip over the right dock's resize edge is: the hover pill's
/// thickness, so the pill is covered too.
const EDGE_COVER: Pixels = px(3.);

/// The appearance of a resize handle that paints nothing, at rest or on hover.
/// The handle keeps its hit area, cursor and drag.
pub(crate) fn unpainted_handle() -> ResizeHandleRenderer {
    Rc::new(|_, _, _| Some(div().into_any_element()))
}

/// Gives the color of the surface the right dock paints.
pub(crate) type SurfaceOf = Rc<dyn Fn(&App) -> Hsla>;

/// gpui-component's [`DockSkin`], with no line on the right dock's edge.
pub(crate) struct ShellDockSkin {
    skin: Rc<DockSkin>,
    right_surface: SurfaceOf,
}

impl ShellDockSkin {
    pub(crate) fn new(skin: Rc<DockSkin>, right_surface: SurfaceOf) -> Self {
        Self {
            skin,
            right_surface,
        }
    }
}

impl DockAreaRenderer for ShellDockSkin {
    fn frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.skin.frame(window, cx)
    }

    fn split_frame(
        &self,
        node: NodeId,
        axis: Axis,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.skin.split_frame(node, axis, window, cx)
    }

    fn center_frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.skin.center_frame(window, cx)
    }

    fn render_split_handle(
        &self,
        handle: &ResizeHandleContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.skin.render_split_handle(handle, window, cx)
    }

    fn closed_dock_extent(&self, placement: DockPlacement) -> Pixels {
        self.skin.closed_dock_extent(placement)
    }

    fn render_dock(
        &self,
        dock: &DockContext,
        content: AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let placement = dock.placement();
        let dock = self.skin.render_dock(dock, content, window, cx);
        if placement != DockPlacement::Right {
            return dock;
        }
        div()
            .relative()
            .size_full()
            .child(dock)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(EDGE_COVER)
                    .bg((self.right_surface)(cx)),
            )
            .into_any_element()
    }

    fn build_placeholder(
        &self,
        state: &PanelState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<dyn BasePanelView>> {
        self.skin.build_placeholder(state, window, cx)
    }

    fn tab_group_renderer(&self) -> Rc<dyn TabGroupRenderer> {
        self.skin.tab_group_renderer()
    }
}
