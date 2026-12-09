//! The window steps the hosts' app tests share: a frame, a click, typing, and reading what
//! is drawn. None of them prints what a person typed.

use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, ElementId, MouseButton, TestAppContext, WindowHandle};
use smithagents_app::views::agents::CLOSE_AGENT_LABEL;

/// Lets every task run, draws a frame, and lets what it started run.
pub fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
}

/// Runs `f` on the window after a fresh frame.
pub fn with_window<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    let mut out = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        out = Some(f(window, cx));
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    out.unwrap_or_else(|| panic!("the window drew no frame"))
}

/// Clicks `id` after a fresh frame, then lets what it started run.
pub fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

/// Clicks the radio named `label` of the radio group `group`.
pub fn choose_by_label(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    group: &'static str,
    label: &str,
) {
    with_window(cx, window, |window, cx| {
        let target = window.within(group).find_by_label(label);
        let id = target
            .path()
            .last()
            .cloned()
            .unwrap_or_else(|| panic!("no radio named {label}"));
        window.within(group).click(id, cx);
    });
    frame(cx, window);
}

/// Puts `text` in the box `id` in place of what it holds.
pub fn type_into(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    text: &str,
) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.click(id, cx);
        window.press("cmd-a", cx);
        window.press("backspace", cx);
        window.input(text, cx);
    });
    frame(cx, window);
}

/// What the box `id` holds.
pub fn value_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> String {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.find(id).value().unwrap_or_default().to_owned()
    })
}

/// The accessible name of `id` (a button's label), when it is drawn.
pub fn name_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|e| e.label().map(str::to_owned))
    })
}

/// Whether `id` is drawn disabled.
pub fn disabled(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|e| e.disabled() == Some(true))
    })
}

/// What `id` reads to assistive technology: a `Label`'s text (its value), else its name;
/// `None` when it is not drawn.
pub fn label_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|e| e.value().or(e.label()).map(str::to_owned))
    })
}

/// Whether a dialog shows.
pub fn dialog_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    with_window(cx, window, |window, cx| window.has_active_dialog(cx))
}

/// Whether `id` is drawn.
pub fn drawn(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Right-clicks the agents pane's item `id`, chooses `Close agent`, and lets the question open.
pub fn ask_to_close(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) {
    cx.update_window(window.into(), |_, window, cx| window.right_click(id, cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    // The context menu is built after the event, deferred.
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let item = window.find_by_label(CLOSE_AGENT_LABEL).bounds().center();
        window.pointer_down(item, MouseButton::Left, cx);
        window.pointer_up(item, MouseButton::Left, cx);
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
}
