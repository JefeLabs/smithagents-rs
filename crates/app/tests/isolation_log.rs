//! What Settings' Isolation group logs: the control a save changes and
//! whether an image of the owner's is named, never the image's name (it can
//! name a private registry), a refusal's sentence or the engine's own text,
//! through an image saved and refused, the default chosen, a check and a build
//! refused. Headless (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own. No failure message here prints the log.

mod common;

use std::io;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use common::intents::{fixed_clock, intent, model_with, FakeIntents};
use common::programs::{programs_status, FakePrograms};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, TestAppContext, WindowHandle};
use smithagents_app::model::Action;
use smithagents_app::shell::ShellOptions;
use smithagents_app::views::settings::{
    isolation_option_id, BUILD_IMAGE_ID, CONFIRM_BUILD_ID, ENGINE_CHECK_ID, OWN_IMAGE_ID,
    OWN_IMAGE_SAVE_ID,
};
use smithagents_core::agent::Isolation;
use smithagents_core::intent::{AgentDefaults, IntentState, Phase};
use smithagents_core::program::{EngineState, ImageState, ImageStatus};

/// The image the owner names, and the sentences the daemon refuses with: each
/// holds its own marker, and none may be in the log.
const IMAGE: &str = "registry.invalid/octo/agent:2";
const IMAGE_REFUSAL: &str = "the image name registry.invalid/octo/agent:2 is refused by the \
                             test's daemon";
const CHECK_REFUSAL: &str = "the check was refused by the test's daemon";
const BUILD_REFUSAL: &str = "the build was refused by the test's daemon";

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window: {e}"));
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    frame(cx, window);
}

/// Types `text` into the field `id` in place of what it holds.
fn type_into(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str, text: &str) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.press("cmd-a", cx);
        window.press("backspace", cx);
        window.input(text, cx);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    frame(cx, window);
}

#[gpui_kit::test]
fn the_isolation_group_logs_the_control_and_never_the_image(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    // A question closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));

    let intents = Rc::new(FakeIntents::default());
    let programs = Rc::new(FakePrograms::default());
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let mut defaults = AgentDefaults::default();
    defaults.isolation.default = Isolation::Container;
    let mut status = programs_status(EngineState::Ready);
    status.container_engine.version = Some("27.3.1".into());
    status.container_engine.image = Some(ImageStatus {
        name: "smithagents-agent:1".into(),
        state: ImageState::Missing,
        sentence: None,
    });
    let mut model = model_with(vec![], vec![], vec![]);
    model.apply(Action::AgentDefaultsLoaded(defaults));
    model.apply(Action::ProgramsLoaded(status));
    let (window, _shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            intent_commands: Some(intents.clone()),
            program_commands: Some(programs.clone()),
            app_state: Some(smithagents_app::app_state::AppStateStore::new(home.path())),
            clock: Some(fixed_clock("2026-11-28T10:04:05-05:00")),
            ..Default::default()
        },
        (1200., 2600.),
    );
    frame(cx, window);

    // An image named and refused, then named and stored.
    intents.queue(Err(FakeIntents::api_error(
        400,
        "invalid_isolation_settings",
        IMAGE_REFUSAL,
    )));
    type_into(cx, window, OWN_IMAGE_ID, IMAGE);
    click(cx, window, OWN_IMAGE_SAVE_ID);
    intents.queue(Ok(intent("x", IntentState::Draft, Phase::Review)));
    click(cx, window, OWN_IMAGE_SAVE_ID);
    // The default chosen, a check refused and a build refused.
    intents.queue(Ok(intent("x", IntentState::Draft, Phase::Review)));
    click(cx, window, isolation_option_id(Isolation::Worktree));
    programs.queue(Err(FakeIntents::api_error(
        409,
        "container_unavailable",
        CHECK_REFUSAL,
    )));
    click(cx, window, ENGINE_CHECK_ID);
    programs.queue(Err(FakeIntents::api_error(
        409,
        "container_unavailable",
        BUILD_REFUSAL,
    )));
    click(cx, window, BUILD_IMAGE_ID);
    click(cx, window, CONFIRM_BUILD_ID);

    let log = captured.text();
    for line in [
        "setting the agent defaults",
        "container image saved",
        "isolation chosen",
        "cannot set the agent defaults",
    ] {
        assert!(log.contains(line), "the log holds {line:?}");
    }
    assert!(
        log.contains("ContainerImage") && log.contains("image=true"),
        "the log says the control and that an image is named"
    );
    assert!(
        log.contains("named=true"),
        "the log says whether an image is named"
    );
    for never in [
        IMAGE,
        "octo/agent",
        "registry.invalid",
        IMAGE_REFUSAL,
        CHECK_REFUSAL,
        BUILD_REFUSAL,
        "refused by the test's daemon",
    ] {
        assert!(!log.contains(never), "the log holds {never:?}");
    }
}
