//! Headless checks of the clone choice of Source repositories' "Add repository": the
//! address field, what is checked before anything is sent, what a clone sends and says
//! while it runs, a refusal shown as the daemon wrote it, and a wait longer than the
//! command timeout.
//!
//! Every shell here is offline and connected, its host commands a [`FakeHosts`]; a wait is
//! the test executor's clock.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use common::hosts::{git_repo, FakeHosts};
use common::steps::{
    choose_by_label, click, disabled, frame, name_of, type_into, value_of, with_window,
};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{TestAppContext, WindowHandle};
use smithagents_app::hosts_vm::{
    ADDRESS_HELP, ADDRESS_PLACEHOLDER, CLONE_CHOICE_LABEL, CLONE_LABEL,
};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::ShellOptions;
use smithagents_app::views::settings::{
    ADDRESS_HELP_ID, ADDRESS_INPUT_ID, ADD_CHOICES_ID, ADD_REPO_ID, REPO_PATH_ERROR_ID,
    REPO_PATH_INPUT_ID,
};
use smithagents_core::agent::Repo;
use smithagents_core::hosts::{CLONE_NOT_HTTPS, INVALID_CLONE_SOURCE};
use smithagents_core::ids::RepoId;

const TIMEOUT: Duration = Duration::from_secs(5);

struct Opened {
    window: WindowHandle<Root>,
    fake: Rc<FakeHosts>,
}

/// An offline shell, connected, with no repository; its host commands a fresh `FakeHosts`
/// (whose connect read is answered empty), its command timeout `TIMEOUT`.
fn open(cx: &mut TestAppContext) -> Opened {
    let fake = Rc::new(FakeHosts::default());
    fake.answer_hosts(Ok(vec![]));
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let (window, _) = open_shell_options(
        cx,
        ShellOptions {
            model,
            host_commands: Some(fake.clone()),
            command_timeout: Some(TIMEOUT),
            ..Default::default()
        },
        (1200., 2600.),
    );
    frame(cx, window);
    Opened { window, fake }
}

fn choose_clone(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    choose_by_label(cx, window, ADD_CHOICES_ID, CLONE_CHOICE_LABEL);
}

/// The line under the path field, if any.
fn line_under_path(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
    name_of(cx, window, REPO_PATH_ERROR_ID)
}

fn cloned_repo() -> Repo {
    git_repo(RepoId::new(), "/path/to/alpha")
}

#[gpui_kit::test]
fn the_clone_choice_asks_for_an_address(cx: &mut TestAppContext) {
    let opened = open(cx);
    let w = opened.window;
    assert_eq!(name_of(cx, w, ADDRESS_INPUT_ID), None);
    assert_eq!(
        name_of(cx, w, ADD_REPO_ID).as_deref(),
        Some("Add repository")
    );
    choose_clone(cx, w);
    with_window(cx, w, |window, _| {
        assert_eq!(
            window.find(ADDRESS_INPUT_ID).placeholder(),
            Some(ADDRESS_PLACEHOLDER)
        );
        assert_eq!(window.find(ADDRESS_HELP_ID).value(), Some(ADDRESS_HELP));
    });
    assert_eq!(name_of(cx, w, ADD_REPO_ID).as_deref(), Some(CLONE_LABEL));
    choose_by_label(cx, w, ADD_CHOICES_ID, "An existing git repository");
    assert_eq!(name_of(cx, w, ADDRESS_INPUT_ID), None);
    assert_eq!(
        name_of(cx, w, ADD_REPO_ID).as_deref(),
        Some("Add repository")
    );
}

#[gpui_kit::test]
fn a_clone_sends_the_folder_and_the_address_and_says_what_it_clones(cx: &mut TestAppContext) {
    let opened = open(cx);
    let w = opened.window;
    choose_clone(cx, w);
    type_into(cx, w, REPO_PATH_INPUT_ID, "/path/to/alpha");
    type_into(
        cx,
        w,
        ADDRESS_INPUT_ID,
        " https://git.example.com/octo/alpha.git ",
    );
    click(cx, w, ADD_REPO_ID);
    assert_eq!(
        opened.fake.clones(),
        [(
            PathBuf::from("/path/to/alpha"),
            "https://git.example.com/octo/alpha.git".to_owned()
        )]
    );
    assert_eq!(
        name_of(cx, w, ADD_REPO_ID).as_deref(),
        Some("Cloning git.example.com/octo/alpha…")
    );
    assert!(disabled(cx, w, ADD_REPO_ID), "the button");
    // The kit does not say whether a text field is disabled, so typing shows it.
    type_into(
        cx,
        w,
        ADDRESS_INPUT_ID,
        "https://git.example.com/octo/beta.git",
    );
    assert_eq!(
        value_of(cx, w, ADDRESS_INPUT_ID),
        " https://git.example.com/octo/alpha.git ",
        "the address field takes no typing while the clone runs"
    );
    opened.fake.release_clone(Ok(cloned_repo()));
    frame(cx, w);
    assert_eq!(
        (
            value_of(cx, w, REPO_PATH_INPUT_ID),
            value_of(cx, w, ADDRESS_INPUT_ID)
        ),
        (String::new(), String::new())
    );
    assert_eq!(line_under_path(cx, w), None);
}

#[gpui_kit::test]
fn an_address_the_daemon_would_refuse_is_said_before_anything_is_sent(cx: &mut TestAppContext) {
    let opened = open(cx);
    let w = opened.window;
    choose_clone(cx, w);
    type_into(cx, w, REPO_PATH_INPUT_ID, "/path/to/alpha");
    for (address, said) in [
        ("ssh://git.example.com/octo/alpha.git", CLONE_NOT_HTTPS),
        ("https://git.example.com", INVALID_CLONE_SOURCE),
    ] {
        type_into(cx, w, ADDRESS_INPUT_ID, address);
        click(cx, w, ADD_REPO_ID);
        assert_eq!(line_under_path(cx, w).as_deref(), Some(said), "{address}");
    }
    assert!(opened.fake.clones().is_empty());
}

#[gpui_kit::test]
fn a_refused_clone_shows_its_sentence_as_the_daemon_wrote_it(cx: &mut TestAppContext) {
    let opened = open(cx);
    let w = opened.window;
    let sentence = "git.example.com refused the clone: it needs a sign-in that can read the repository. Host Plug on this runtime: signed out.";
    opened
        .fake
        .answer_clone(Err(FakeHosts::api_error(502, "clone_refused", sentence)));
    choose_clone(cx, w);
    type_into(cx, w, REPO_PATH_INPUT_ID, "/path/to/alpha");
    type_into(
        cx,
        w,
        ADDRESS_INPUT_ID,
        "https://git.example.com/octo/alpha.git",
    );
    click(cx, w, ADD_REPO_ID);
    assert_eq!(line_under_path(cx, w).as_deref(), Some(sentence));
}

#[gpui_kit::test]
fn a_clone_waits_longer_than_the_command_timeout(cx: &mut TestAppContext) {
    let opened = open(cx);
    let w = opened.window;
    choose_clone(cx, w);
    type_into(cx, w, REPO_PATH_INPUT_ID, "/path/to/alpha");
    type_into(
        cx,
        w,
        ADDRESS_INPUT_ID,
        "https://git.example.com/octo/alpha.git",
    );
    click(cx, w, ADD_REPO_ID);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_secs(1));
    frame(cx, w);
    assert_eq!(
        line_under_path(cx, w),
        None,
        "still waiting after the command timeout"
    );
    opened.fake.release_clone(Ok(cloned_repo()));
    frame(cx, w);
    assert_eq!(
        (
            value_of(cx, w, REPO_PATH_INPUT_ID),
            value_of(cx, w, ADDRESS_INPUT_ID)
        ),
        (String::new(), String::new()),
        "the clone was added"
    );
    assert_eq!(line_under_path(cx, w), None);
}
