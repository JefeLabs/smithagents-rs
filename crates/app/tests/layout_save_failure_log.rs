//! What the shell logs when the dock layout and the window bounds cannot be
//! saved: the `io::ErrorKind` and fixed words, never a folder, a path or an
//! error's text. Headless (`#[gpui_kit::test]`): no real window, no daemon.
//! The app home is a scratch folder.
//!
//! A test binary of its own, with one test, beside `layout_log.rs` (which
//! holds one test too): the log capture is a subscriber of this thread, but
//! `tracing` keeps whether a log statement is enabled in one cache for the
//! whole process, so a second test of the same binary could find a statement
//! switched off while the other listens.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::root::{engine_on, no_remote, offline_shells, open_root, NoWindowHost};
use gpui_kit::TestAppContext;
use smithagents_app::app_root::AppRootOptions;
use smithagents_app::shell::Quit;
use smithagents_app::view_models::LeftPaneMode;
use smithagents_test_support::log_capture;

#[gpui_kit::test]
fn a_failed_save_logs_the_io_kind_and_no_path_and_no_error_text(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;

    let (_log, captured) = log_capture();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (tab_host, _host, _) = engine_on(NoWindowHost::default());
    let (shells, _) = offline_shells(&home, |_| vec![]);
    let (_window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.clone(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home),
        },
    );
    let state = root.read_with(cx, |root, cx| root.shell().read(cx).state().clone());
    state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    // The folder takes no new file: every save of the shell fails.
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o500)).unwrap();
    drop(root);
    cx.update(|cx| cx.dispatch_action(&Quit));
    cx.run_until_parked();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();

    let log = captured.text();
    let folder = home.display().to_string();
    let lines_with = |words: &str| -> Vec<String> {
        log.lines()
            .filter(|line| line.contains(words))
            .map(str::to_owned)
            .collect()
    };
    // Each failure's own warning is required, not any failure line.
    let layout = lines_with("cannot save the dock layout");
    let bounds = lines_with("cannot save the window bounds");
    assert!(!layout.is_empty(), "no dock layout save failed: {log}");
    assert!(!bounds.is_empty(), "no window bounds save failed: {log}");
    for line in layout.iter().chain(&bounds) {
        assert!(!line.contains(&folder), "{line}");
        assert!(!line.to_lowercase().contains("permission denied"), "{line}");
        assert!(line.contains("PermissionDenied"), "{line}");
    }
}
