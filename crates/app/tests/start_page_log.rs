//! The start page's focus guard, read from its log: it acts when the shell
//! under the page takes the focus, and not when another app comes forward
//! and this one comes back. Headless (`#[gpui_kit::test]`): no real window,
//! no daemon.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. In a
//! binary whose other tests run the same code on their own threads, without
//! a subscriber, that record can say "never" while this test listens, and the
//! line is lost.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::sync::{Arc, Mutex};

use common::root::{no_remote, offline_shells, open_root, recording_engine};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, ElementId, Entity, TestAppContext, VisualTestContext, WindowHandle,
};
use smithagents_app::app_root::{AppRoot, AppRootOptions};
use smithagents_app::shell::ToggleAgentsPane;
use smithagents_app::views::title_bar::TITLE_TEXT_ID;

/// What the guard logs when it gives the focus back to the page.
const GUARD: &str = "the shell took the focus under the start page";

/// Log lines written while the test runs.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    cx.update_window(window.into(), |_, window, cx| window.press(key, cx))
        .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

/// Makes the window the active one, as the app's is: focus listeners hear
/// only an active window's focus. The test platform activates a window in a
/// task of its own, which is run here, so the window is active on return.
fn activate(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    frame(cx, window);
}

/// Whether the focus is in the shell: its own keys act.
fn shell_has_focus(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    let mut available = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        available = window.is_action_available(&ToggleAgentsPane, cx);
    })
    .unwrap();
    available
}

fn page_shown(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> bool {
    root.read_with(cx, |root, _| root.page_shown())
}

#[gpui_kit::test]
fn the_guard_acts_when_the_shell_takes_the_focus_not_when_the_app_is_left(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (tab_host, _, _) = recording_engine();
    let (shells, _) = offline_shells(home.path(), |_| vec![]);
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.path().to_owned(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(home.path()),
        },
    );
    activate(cx, window);
    press(cx, window, "cmd-shift-o");
    assert!(page_shown(cx, &root));
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();
    let _log = tracing::subscriber::set_default(subscriber);

    // Another app comes forward, then this one again.
    VisualTestContext::from_window(window.into(), cx).deactivate_window();
    frame(cx, window);
    activate(cx, window);
    assert!(!captured.text().contains(GUARD), "{}", captured.text());
    assert!(!shell_has_focus(cx, window));
    assert!(page_shown(cx, &root));

    // The title bar is the shell's.
    click(cx, window, TITLE_TEXT_ID);
    assert!(!shell_has_focus(cx, window));
    assert!(captured.text().contains(GUARD), "{}", captured.text());
}
