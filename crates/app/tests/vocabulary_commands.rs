//! The vocabulary commands of the link: a shell given commands uses them, a
//! shell with neither commands nor a link has none, and the save reads no
//! status of its own. The link's own methods are thin (they send the client's
//! calls), and `tests/link.rs` runs them against a real daemon.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use common::ui::open_shell_options;
use common::vocabulary::{FakeVocabulary, VocabularyCall};
use futures::executor::block_on;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::ShellOptions;
use smithagents_core::overrides::PluginVocabulary;

/// A model that is connected, as a shell the commands can be asked of.
fn connected_model() -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model
}

#[gpui_kit::test]
fn a_shell_given_vocabulary_commands_uses_them(cx: &mut gpui_kit::TestAppContext) {
    let fake = Rc::new(FakeVocabulary::default());
    let (_window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: connected_model(),
            vocabulary_commands: Some(fake.clone()),
            ..Default::default()
        },
        (900., 600.),
    );
    let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
    let answer = connection.read_with(cx, |conn, _| {
        conn.vocabulary_commands()
            .map(|commands| commands.plugin_vocabulary("github"))
    });
    let answer = answer.expect("the connection holds the injected commands");
    assert_eq!(
        fake.sent(),
        vec![VocabularyCall::Vocabulary {
            plugin: "github".into()
        }]
    );
    fake.answer_vocabulary(Ok(PluginVocabulary::default()));
    assert_eq!(
        block_on(answer).expect("the fake's answer"),
        PluginVocabulary::default()
    );
    // The facade hands out the same ones.
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let has = state.read_with(cx, |state, _| state.vocabulary_commands().is_some());
    assert!(has, "the shell state holds the commands too");
}

#[gpui_kit::test]
fn a_shell_with_neither_commands_nor_a_link_has_none(cx: &mut gpui_kit::TestAppContext) {
    let (_window, shell) = open_shell_options(cx, ShellOptions::default(), (900., 600.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let none = state.read_with(cx, |state, _| state.vocabulary_commands().is_none());
    assert!(none, "a sheet says \"not connected\" instead of asking");
    let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
    let none = connection.read_with(cx, |conn, _| conn.vocabulary_commands().is_none());
    assert!(none, "the connection domain has none either");
}

#[test]
fn the_save_reads_no_status_of_its_own() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let text = std::fs::read_to_string(root.join("link/vocabulary.rs"))
        .unwrap_or_else(|e| panic!("could not read link/vocabulary.rs: {e}"));
    // Code only: a comment may explain the road in the words the code must not use.
    let code: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();
    for word in [".plugin(", ".plugins(", "Action::"] {
        assert!(
            !code.iter().any(|line| line.contains(word)),
            "the module reads no status and sends the model nothing: {word}"
        );
    }
    assert!(
        code.iter()
            .any(|line| line.contains(".set_plugin_vocabulary(")),
        "the save sends its PUT"
    );
}
