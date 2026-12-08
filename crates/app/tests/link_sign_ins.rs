//! The sign-in commands of the link: with no connection each answers "not
//! connected" and runs nothing; a shell given commands uses them, and a shell
//! with neither commands nor a link has none. The fake that stands in for the
//! link records what was sent and answers when the test says so.
//!
//! The link never starts a real daemon here: its daemon's path does not exist.
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::sign_ins::{sign_ins_overview, FakeSignIns, SignInCall, SignInReply};
use common::ui::open_shell_options;
use common::{fake_claude, TestHome};
use futures::executor::block_on;
use smithagents_app::link::{
    AssignError, AssignStep, DaemonLink, LinkConfig, LinkError, SignInCommands,
};
use smithagents_app::shell::ShellOptions;
use smithagents_client::SpawnOptions;
use smithagents_core::agent::AgentProgram;
use smithagents_core::sign_ins::SignInChoice;

/// The config of `tests/link.rs`' `config_with_bin`, stand-in flags included,
/// with the daemon's executable at `bin`.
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
async fn sign_in_commands_need_a_connection() {
    let home = TestHome::new();
    let cfg = config_with_bin(&home, &home.scratch().join("no-such-daemon"));
    let (link, _rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("the link: {e}"));

    assert!(matches!(
        link.refresh_sign_ins().await,
        Err(LinkError::NotConnected)
    ));
    assert!(matches!(
        link.check_sign_ins(None).await,
        Err(LinkError::NotConnected)
    ));
    assert!(matches!(
        link.check_sign_ins(Some("agents:claude_code")).await,
        Err(LinkError::NotConnected)
    ));
    assert!(matches!(
        link.set_sign_in_interval(Some(30)).await,
        Err(LinkError::NotConnected)
    ));
    assert!(matches!(
        link.sign_agents_out(AgentProgram::ClaudeCode).await,
        Err(LinkError::NotConnected)
    ));
    assert!(matches!(
        link.try_again(AgentProgram::ClaudeCode).await,
        Err(LinkError::NotConnected)
    ));
    let step = AssignStep::Choice {
        program: AgentProgram::ClaudeCode,
        choice: SignInChoice::Machine,
        label: None,
        assigned_on: None,
    };
    assert!(matches!(
        link.assign(vec![step]).await,
        Err(AssignError {
            done: 0,
            error: LinkError::NotConnected
        })
    ));
    assert!(matches!(
        link.assign(Vec::new()).await,
        Err(AssignError {
            done: 0,
            error: LinkError::NotConnected
        })
    ));
}

#[gpui_kit::test]
fn a_shell_with_no_link_has_no_sign_in_commands(cx: &mut gpui_kit::TestAppContext) {
    let (_window, shell) = open_shell_options(cx, ShellOptions::default(), (900., 600.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let none = state.read_with(cx, |state, _| state.sign_in_commands().is_none());
    assert!(none, "a view says \"not connected\" instead of asking");
    let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
    let none = connection.read_with(cx, |conn, _| conn.sign_in_commands().is_none());
    assert!(none, "the connection domain has none either");
}

#[gpui_kit::test]
fn a_shell_given_sign_in_commands_uses_them(cx: &mut gpui_kit::TestAppContext) {
    let fake = Rc::new(FakeSignIns::default());
    fake.queue(SignInReply::Overview(sign_ins_overview()));
    let (_window, shell) = open_shell_options(
        cx,
        ShellOptions {
            sign_in_commands: Some(fake.clone()),
            ..Default::default()
        },
        (900., 600.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let answer = state.read_with(cx, |state, _| {
        state
            .sign_in_commands()
            .map(SignInCommands::refresh_sign_ins)
    });
    let answer = answer.unwrap_or_else(|| panic!("the injected commands are the shell's"));
    assert_eq!(*fake.calls.borrow(), vec![SignInCall::Refresh]);
    let overview = block_on(answer).unwrap_or_else(|e| panic!("the fake's answer: {e}"));
    assert_eq!(overview, sign_ins_overview());

    // The connection's domain hands out the same ones.
    let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
    let has = connection.read_with(cx, |conn, _| conn.sign_in_commands().is_some());
    assert!(has, "the connection domain holds the commands too");
}
