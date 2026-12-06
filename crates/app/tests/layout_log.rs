//! What the root and the shell log when the web engine cannot attach and when
//! the dock layout is saved: fixed words, never a folder, a path or an
//! error's text. Headless (`#[gpui_kit::test]`): no real window, no daemon.
//! The app home is a scratch folder.
//!
//! A test binary of its own, with one test, for the reason
//! `start_page_log.rs` gives: a log line a test of another binary reads
//! without a subscriber could be lost to this one. The log capture is a
//! subscriber of one thread, but `tracing` keeps whether a statement is
//! enabled in one cache for the whole process, so the failed-save test
//! lives in a binary of its own, `layout_save_failure_log.rs`.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::root::{engine_on, no_remote, offline_shells, open_root, NoWindowHost};
use gpui_kit::TestAppContext;
use smithagents_app::app_root::AppRootOptions;
use smithagents_app::layout_store::LayoutStore;
use smithagents_app::shell::Quit;
use smithagents_app::view_models::LeftPaneMode;
use smithagents_test_support::log_capture;

#[gpui_kit::test]
fn the_log_names_no_path_and_no_error_text_over_an_attach_and_a_layout_save(
    cx: &mut TestAppContext,
) {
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
    // A change whose save is still debounced when Quit comes.
    let state = root.read_with(cx, |root, cx| root.shell().read(cx).state().clone());
    state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx)
    });
    drop(root);
    cx.update(|cx| cx.dispatch_action(&Quit));
    cx.run_until_parked();

    assert!(
        LayoutStore::new(&home).load().is_some(),
        "the layout was saved"
    );
    let log = captured.text();
    // Other lines of the app (its stores reading a missing file) are not
    // this test's: it reads the two lines it is about.
    let line_of = |words: &str| {
        log.lines()
            .find(|line| line.contains(words))
            .unwrap_or_else(|| panic!("no line says {words:?}: {log}"))
            .to_owned()
    };
    let saved = line_of("saved the dock layout");
    let attach = line_of("the web engine cannot attach");
    let folder = home.display().to_string();
    assert!(!saved.contains(&folder), "{saved}");
    assert!(!attach.contains(&folder), "{attach}");
    assert!(!attach.contains("no window"), "{attach}");
    // The window bounds' line is the same sentence, and never names the folder.
    let bounds = line_of("saved the window bounds");
    assert!(!bounds.contains(&folder), "{bounds}");
}
