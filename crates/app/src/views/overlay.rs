//! Central overlay occlusion helpers for native center webviews.
//!
//! Modal dialogs (`open_dialog`, `open_alert_dialog`), dropdown menus
//! (`occlude_dropdown`, `set_menu_occluded`), and context menus
//! (`occlude_popup_menu`) acquire [`OcclusionGuard`]s on the window's
//! [`Engine`] so native child webviews never paint over GPUI overlays.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::dialog::{AlertDialog, Dialog};
use gpui_kit::component::menu::{DropdownMenu, PopupMenu};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{
    Anchor, AnyWindowHandle, App, BorrowAppContext as _, Context, DismissEvent, Global,
    IntoElement, Window,
};

use crate::engine::{Engine, OcclusionGuard, OverlayLayer};

struct WindowOverlayEntry {
    engine: Engine,
    dialog: Option<OcclusionGuard>,
    menu: Option<OcclusionGuard>,
}

#[derive(Default)]
struct WindowOverlays(HashMap<AnyWindowHandle, WindowOverlayEntry>);

impl Global for WindowOverlays {}

/// Registers `engine` for `window` so dialogs and menus opened inside that
/// window acquire [`OcclusionGuard`]s automatically.
pub(crate) fn register_window_engine(window: &Window, engine: &Engine, cx: &mut App) {
    let handle = window.window_handle();
    if !cx.has_global::<WindowOverlays>() {
        cx.set_global(WindowOverlays::default());
    }
    cx.update_global::<WindowOverlays, _>(|map, _| {
        map.0.insert(
            handle,
            WindowOverlayEntry {
                engine: engine.clone(),
                dialog: None,
                menu: None,
            },
        );
    });
}

/// Unregisters `window_handle` when the root/window closes, releasing any
/// remaining dialog or menu guards.
pub(crate) fn unregister_window_engine(window_handle: AnyWindowHandle, cx: &mut App) {
    if !cx.has_global::<WindowOverlays>() {
        return;
    }
    cx.update_global::<WindowOverlays, _>(|map, _| {
        map.0.remove(&window_handle);
    });
}

fn engine_for(window: &Window, cx: &App) -> Option<Engine> {
    cx.try_global::<WindowOverlays>()
        .and_then(|map| map.0.get(&window.window_handle()))
        .map(|entry| entry.engine.clone())
}

/// Keeps the window's `OverlayLayer::Dialog` guard in sync with
/// `window.has_active_dialog(cx)` so Escape/backdrop dismissal or
/// `close_dialog` always releases occlusion.
pub(crate) fn sync_dialog_occlusion(window: &mut Window, cx: &mut App) {
    let active = window.has_active_dialog(cx);
    let handle = window.window_handle();
    if !cx.has_global::<WindowOverlays>() {
        return;
    }
    cx.update_global::<WindowOverlays, _>(|map, _| {
        let Some(entry) = map.0.get_mut(&handle) else {
            return;
        };
        if active && entry.dialog.is_none() {
            entry.dialog = Some(entry.engine.occlude(OverlayLayer::Dialog));
        } else if !active && entry.dialog.is_some() {
            entry.dialog = None;
        }
    });
}

/// Opens a modal [`Dialog`] while holding an [`OverlayLayer::Dialog`] occlusion guard.
pub(crate) fn open_dialog<F>(window: &mut Window, cx: &mut App, build: F)
where
    F: Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
{
    let handle = window.window_handle();
    if cx.has_global::<WindowOverlays>() {
        cx.update_global::<WindowOverlays, _>(|map, _| {
            if let Some(entry) = map.0.get_mut(&handle) {
                if entry.dialog.is_none() {
                    entry.dialog = Some(entry.engine.occlude(OverlayLayer::Dialog));
                }
            }
        });
    }
    window.open_dialog(cx, build);
}

/// Opens a modal [`AlertDialog`] while holding an [`OverlayLayer::Dialog`] occlusion guard.
pub(crate) fn open_alert_dialog<F>(window: &mut Window, cx: &mut App, build: F)
where
    F: Fn(AlertDialog, &mut Window, &mut App) -> AlertDialog + 'static,
{
    let handle = window.window_handle();
    if cx.has_global::<WindowOverlays>() {
        cx.update_global::<WindowOverlays, _>(|map, _| {
            if let Some(entry) = map.0.get_mut(&handle) {
                if entry.dialog.is_none() {
                    entry.dialog = Some(entry.engine.occlude(OverlayLayer::Dialog));
                }
            }
        });
    }
    window.open_alert_dialog(cx, build);
}

/// Updates the window's [`OverlayLayer::Menu`] occlusion guard for a dropdown menu.
pub(crate) fn set_menu_occluded(open: bool, window: &Window, cx: &mut App) {
    let handle = window.window_handle();
    if !cx.has_global::<WindowOverlays>() {
        return;
    }
    cx.update_global::<WindowOverlays, _>(|map, _| {
        let Some(entry) = map.0.get_mut(&handle) else {
            return;
        };
        if open && entry.menu.is_none() {
            entry.menu = Some(entry.engine.occlude(OverlayLayer::Menu));
        } else if !open {
            entry.menu = None;
        }
    });
}

/// Builds a dropdown menu on `trigger` that acquires [`OverlayLayer::Menu`]
/// occlusion while open.
pub(crate) fn dropdown_menu<T: DropdownMenu>(
    trigger: T,
    f: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> impl IntoElement {
    trigger
        .dropdown_menu(f)
        .on_open_change(|open, window, cx| set_menu_occluded(*open, window, cx))
}

/// Builds an anchored dropdown menu on `trigger` that acquires
/// [`OverlayLayer::Menu`] occlusion while open.
pub(crate) fn dropdown_menu_with_anchor<T: DropdownMenu>(
    trigger: T,
    anchor: impl Into<Anchor>,
    f: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> impl IntoElement {
    trigger
        .dropdown_menu_with_anchor(anchor, f)
        .on_open_change(|open, window, cx| set_menu_occluded(*open, window, cx))
}

/// Acquires an [`OverlayLayer::Menu`] occlusion guard for the lifetime of an
/// open [`PopupMenu`] (such as a right-click context menu), releasing on dismiss.
pub(crate) fn occlude_popup_menu(window: &Window, cx: &mut Context<PopupMenu>) {
    let Some(engine) = engine_for(window, cx) else {
        return;
    };
    let guard = Rc::new(RefCell::new(Some(engine.occlude(OverlayLayer::Menu))));
    cx.subscribe(&cx.entity(), move |_, _, _: &DismissEvent, _| {
        guard.borrow_mut().take();
    })
    .detach();
}
