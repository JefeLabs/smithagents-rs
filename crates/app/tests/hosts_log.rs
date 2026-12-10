//! What the app logs of a repository's host, a clone, the pull request's form and the agents
//! notices: never an identity, an address, a folder or a sentence of the daemon's, through the
//! connect's hosts read refused, Settings' clone and the record's clone each refused, the
//! form's request refused, an agent's close refused, and the bar's draft and delivery refused.
//! Headless (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log line, one record of
//! whether anyone wants it, shared by every thread. The capture is the process's global
//! subscriber at TRACE, as the app sets its own. No failure message here prints the log.

mod common;

use std::cell::Cell;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use common::hosts::{host_plugin_status, pull_request_draft, ready_host, FakeHosts, HostCall};
use common::steps::{ask_to_close, choose_by_label, click, frame, type_into, with_window};
use common::tools::item;
use common::ui::{agent, fake_connection, open_shell_options};
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use serde_json::json;
use smithagents_app::hosts_vm::CLONE_CHOICE_LABEL;
use smithagents_app::link::{AgentCommands, LinkError};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::shell_state::{SelectedRecord, ShellState};
use smithagents_app::views::agent_bar::{DELIVER_ID, OPEN_PULL_REQUEST_ID};
use smithagents_app::views::agents::{agent_row_id, CONFIRM_CLOSE_ID};
use smithagents_app::views::pull_request_form::{
    self, PULL_REQUEST_CANCEL_ID, PULL_REQUEST_SUBMIT_ID,
};
use smithagents_app::views::record_pane::{CLONE_CONFIRM_ID, CLONE_FOLDER_ID};
use smithagents_app::views::settings::{
    ADDRESS_INPUT_ID, ADD_CHOICES_ID, ADD_REPO_ID, REPO_PATH_INPUT_ID,
};
use smithagents_core::agent::{AddSourceControl, Agent, DeliverAnswer, Isolation, Repo};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, RepoId};

const MARK: &str = "hosts-log-mark-4417";

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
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

/// Agent commands whose close and delivery are refused with `MARK` in their sentence; nothing
/// else is asked.
#[derive(Default)]
struct Refusing {
    /// The deliveries asked for.
    delivers: Cell<usize>,
}

impl AgentCommands for Refusing {
    fn create_agent(
        &self,
        repo_id: RepoId,
        _: Option<Isolation>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        panic!("an agent was created in {repo_id}")
    }
    fn close_agent(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        async {
            Err(FakeHosts::api_error(
                409,
                "turn_in_progress",
                &format!("{MARK} a turn is in progress"),
            ))
        }
        .boxed_local()
    }
    fn close_agent_discarding(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        panic!("an agent's work was discarded")
    }
    fn deliver_agent(
        &self,
        _: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
        self.delivers.set(self.delivers.get() + 1);
        async {
            Err(FakeHosts::api_error(
                409,
                "delivery_credential_missing",
                &format!("Delivering needs a token for git.example.com. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml. Host Plug's sign-in on this runtime: {MARK} /path/to/alpha Parser reads."),
            ))
        }
        .boxed_local()
    }
    fn add_repo(
        &self,
        path: &Path,
        _: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        panic!("a repository was added: {}", path.display())
    }
    fn set_source_control(
        &self,
        id: RepoId,
        _: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        panic!("the source control of {id} was switched")
    }
}

/// `Host Plug`'s repository record `alpha`, which offers a clone.
fn alpha_record() -> SelectedRecord {
    SelectedRecord {
        tool_id: "hostplug:repos".into(),
        plugin_id: "hostplug".into(),
        resource: "repos".into(),
        item: item(
            "git.example.com/octo/alpha",
            "alpha",
            json!({ "repository": "git.example.com/octo/alpha",
                    "clone_url": "https://git.example.com/octo/alpha.git" }),
        ),
    }
}

/// The form opened again with its request held: Cancel and Escape are tried, then the held
/// request is refused with the sentence, which is said in the form that was still there.
fn cancel_attempts_while_a_request_waits(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    agent: AgentId,
    fake: &FakeHosts,
    refused: &dyn Fn(&str) -> LinkError,
) {
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    cx.update_window(window.into(), |_, window, cx| {
        pull_request_form::open(services, pull_request_draft(agent, true, None), window, cx)
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
    click(cx, window, PULL_REQUEST_SUBMIT_ID);
    click(cx, window, PULL_REQUEST_CANCEL_ID);
    with_window(cx, window, |window, cx| window.press("escape", cx));
    frame(cx, window);
    fake.release_open(Err(refused("pull_request_waiting")));
    frame(cx, window);
    click(cx, window, PULL_REQUEST_CANCEL_ID);
}

/// The bar's two refusals: `mercury`'s pull request, its repository's host made ready, then
/// the delivery of a container agent that arrives after the Settings steps. Both are asked.
fn the_bar_s_refusals(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    state: &Entity<ShellState>,
    (fake, refusing): (&FakeHosts, &Refusing),
    mercury: &Agent,
) {
    let jupiter = Agent {
        isolation: Isolation::Container,
        ..agent("Jupiter")
    };
    let at = "2026-11-24T10:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a time: {e}"));
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::RepoHostsLoaded(vec![ready_host(
                mercury.repo_id,
                "git.example.com/octo/alpha",
            )]),
            cx,
        );
        state.dispatch(
            Action::Event(Event {
                seq: 2,
                at,
                kind: EventKind::AgentCreated(jupiter.clone()),
            }),
            cx,
        );
        state.dispatch(Action::OpenTab(mercury.id), cx);
    });
    frame(cx, window);
    click(cx, window, OPEN_PULL_REQUEST_ID);
    assert!(
        fake.sent().contains(&HostCall::Draft(mercury.id)),
        "the bar's draft was not asked for"
    );
    state.update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(jupiter.id), cx)
    });
    frame(cx, window);
    click(cx, window, DELIVER_ID);
    assert_eq!(
        refusing.delivers.get(),
        1,
        "the bar's delivery was not asked for"
    );
}

#[gpui_kit::test]
fn the_hosts_paths_log_no_identity_no_address_and_no_sentence(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    cx.update(|cx| cx.set_reduce_motion(true));
    let refused = |code: &str| {
        FakeHosts::api_error(
            409,
            code,
            &format!("{MARK} git.example.com/octo/alpha /path/to/alpha Parser reads"),
        )
    };
    let fake = Rc::new(FakeHosts::default());
    fake.answer_hosts(Err(refused("store_unavailable"))); // the connect's read
    fake.answer_clone(Err(refused("clone_refused"))); // Settings' clone
    fake.answer_clone(Err(refused("clone_failed"))); // the record's clone
    fake.answer_open(Err(refused("pull_request_waiting"))); // the form's start
    fake.answer_draft(Err(refused("host_signed_out"))); // the bar's draft
    let refusing = Rc::new(Refusing::default());
    let mercury = agent("Mercury");
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![mercury.clone()],
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            host_commands: Some(fake.clone()),
            commands: Some(refusing.clone()),
            connection_info: Some(fake_connection()),
            workspace_is_remote: true,
            runtime_name: Some("build box".to_owned()),
            ..Default::default()
        },
        (1200., 2600.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);

    choose_by_label(cx, window, ADD_CHOICES_ID, CLONE_CHOICE_LABEL);
    type_into(cx, window, REPO_PATH_INPUT_ID, "/path/to/alpha");
    type_into(
        cx,
        window,
        ADDRESS_INPUT_ID,
        "https://git.example.com/octo/alpha.git",
    );
    click(cx, window, ADD_REPO_ID);

    let status = host_plugin_status();
    let tools = status.tools.clone();
    state.update(cx, |state, cx| {
        state.dispatch(Action::RepoHostsLoaded(vec![]), cx);
        state.dispatch(
            Action::PluginsLoaded {
                plugins: vec![status],
                tools,
            },
            cx,
        );
    });
    state.update(cx, |state, cx| state.select_record(alpha_record(), cx));
    frame(cx, window);
    click(cx, window, "record-clone");
    type_into(cx, window, CLONE_FOLDER_ID, "/path/to/alpha");
    click(cx, window, CLONE_CONFIRM_ID);

    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    cx.update_window(window.into(), |_, window, cx| {
        pull_request_form::open(
            services,
            pull_request_draft(mercury.id, true, None),
            window,
            cx,
        )
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
    click(cx, window, PULL_REQUEST_SUBMIT_ID);
    click(cx, window, PULL_REQUEST_CANCEL_ID);
    cancel_attempts_while_a_request_waits(cx, window, shell, mercury.id, &fake, &refused);

    ask_to_close(cx, window, agent_row_id(mercury.id));
    click(cx, window, CONFIRM_CLOSE_ID);
    the_bar_s_refusals(cx, window, &state, (&fake, &refusing), &mercury);

    let text = captured.text();
    for said in [MARK, "git.example.com", "/path/to/alpha", "Parser reads"] {
        assert!(
            !text.contains(said),
            "the log holds words of the daemon's or of the person's"
        );
    }
}
