//! The program commands of the link: with no connection each answers "not
//! connected" and runs nothing; a shell given commands uses them, and a shell
//! with neither commands nor a link has none. The fake that stands in for the
//! link records what was sent and answers from its queue.
//!
//! The link never starts a real daemon here: its daemon's path does not exist.
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::programs::{programs_status, FakePrograms, ProgramCall};
use common::ui::open_shell_options;
use common::{fake_claude, TestHome};
use futures::executor::block_on;
use smithagents_app::link::{DaemonLink, LinkConfig, LinkError, ProgramCommands};
use smithagents_app::shell::ShellOptions;
use smithagents_client::SpawnOptions;
use smithagents_core::program::EngineState;

/// The config of `tests/link_sign_ins.rs`' `config_with_bin`, stand-in flags
/// included, with the daemon's executable at `bin`.
fn config_with_bin(home: &TestHome, bin: &std::path::Path) -> LinkConfig {
    let mut config = LinkConfig::new(
        home.path().to_owned(),
        bin.to_owned(),
        env!("CARGO_PKG_VERSION").to_owned(),
    );
    *config
        .spawn_mut()
        .unwrap_or_else(|| panic!("a local link spawns its daemon")) = SpawnOptions {
        args: vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--idle-timeout-secs".into(),
            "120".into(),
        ],
        env: Vec::new(),
    };
    let spawn = config
        .spawn_mut()
        .unwrap_or_else(|| panic!("a local link spawns its daemon"));
    spawn.args.extend(common::no_agy_or_codex(home.path()));
    config.backoff_min = Duration::from_millis(50);
    config.backoff_max = Duration::from_millis(200);
    config
}

#[tokio::test]
async fn program_commands_need_a_connection() {
    let home = TestHome::new();
    let cfg = config_with_bin(&home, &home.scratch().join("no-such-daemon"));
    let (link, _rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("the link: {e}"));
    assert!(matches!(
        link.check_programs().await,
        Err(LinkError::NotConnected)
    ));
    assert!(matches!(
        link.build_container_image().await,
        Err(LinkError::NotConnected)
    ));
}

#[gpui_kit::test]
fn a_shell_given_program_commands_uses_them(cx: &mut gpui_kit::TestAppContext) {
    let fake = Rc::new(FakePrograms::default());
    fake.queue(Ok(programs_status(EngineState::Ready)));
    let (_window, shell) = open_shell_options(
        cx,
        ShellOptions {
            program_commands: Some(fake.clone()),
            ..Default::default()
        },
        (900., 600.),
    );
    let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
    let answer = connection.read_with(cx, |conn, _| {
        conn.program_commands().map(ProgramCommands::check_programs)
    });
    let answer = answer.unwrap_or_else(|| panic!("no program commands"));
    let answer = block_on(answer);
    assert_eq!(
        answer.map(|status| status.container_engine.state).ok(),
        Some(EngineState::Ready)
    );
    assert_eq!(*fake.calls.borrow(), [ProgramCall::Check]);
}

/// With a link and no commands of its own, a shell asks the link: the
/// connection's domain and the shell's state both hand it out.
#[gpui_kit::test]
fn a_shell_with_a_link_and_no_program_commands_asks_the_link(cx: &mut gpui_kit::TestAppContext) {
    common::ui::allow_link_threads(cx);
    let home = TestHome::new();
    let cfg = config_with_bin(&home, &home.scratch().join("no-such-daemon"));
    let (_window, shell) = open_shell_options(
        cx,
        ShellOptions {
            link: Some(cfg),
            ..Default::default()
        },
        (900., 600.),
    );
    let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
    assert!(
        connection.read_with(cx, |conn, _| conn.program_commands().is_some()),
        "the connection domain has no commands though it has a link"
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    assert!(
        state.read_with(cx, |state, _| state.program_commands().is_some()),
        "the shell's state has no commands though it has a link"
    );
}

#[gpui_kit::test]
fn a_shell_with_no_link_has_no_program_commands(cx: &mut gpui_kit::TestAppContext) {
    let (_window, shell) = open_shell_options(cx, ShellOptions::default(), (900., 600.));
    let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
    assert!(connection.read_with(cx, |conn, _| conn.program_commands().is_none()));
}
