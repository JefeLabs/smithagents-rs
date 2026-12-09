//! Area 8 architectural tests covering render isolation, pure render,
//! `CommandSlot` cancellation/outcomes, `RunSheet` leak/Workspace-switch
//! cancellation, and non-blocking `DaemonLink` teardown / `hold_link_off` (S1).
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::action_runs::{approved, proposed};
use common::programs::programs_status;
use common::remote::scripted_config;
use common::secrets::design_overview;
use common::sign_ins::overview;
use common::tools::{github_with_actions, FakeTools};
use common::ui::{agent, open_shell, open_shell_options};
use futures::channel::oneshot;
use futures::future::BoxFuture;
use futures::FutureExt as _;
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Context, TestAppContext, WindowHandle};
use smithagents_app::link::{LinkConfig, LinkError};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::sheet_vm::SheetRuns;
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellDispatcher;
use smithagents_app::views::command_slot::{CommandOutcome, CommandSlot};
use smithagents_app::views::run_sheet::{self, RUN_SHEET_APPROVE_ID, RUN_SHEET_ID};
use smithagents_client::remote::{
    Bundle, CheckReport, DaemonLog, Forward, MachineCheck, Remote, RemoteConfig, RemoteError, Route,
};
use smithagents_core::agent::{Agent, Repo};
use smithagents_core::daemon::{DaemonInfo, DaemonVersion};
use smithagents_core::program::EngineState;
use smithagents_core::sign_ins::{SignInChoice, SignInHoldReason};

fn connected_model(agents: Vec<Agent>, repos: Vec<Repo>) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model.apply(Action::Snapshot {
        agents,
        repos,
        latest_seq: 0,
    });
    model
}

fn render_frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn secrets_state_update_wakes_only_secrets_section_not_agents_or_intents(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let (window, shell) = open_shell(cx, connected_model(vec![mercury], Vec::new()));
    render_frame(cx, window);

    let (services, agents_pane, intents_pane, secrets_section) =
        shell.read_with(cx, |shell, cx| {
            let settings = shell.settings_pane().read(cx);
            (
                shell.services().clone(),
                shell.agents_pane().clone(),
                shell.intents_pane().clone(),
                settings.secrets_section().clone(),
            )
        });

    let agents_wakes = Rc::new(Cell::new(0usize));
    let intents_wakes = Rc::new(Cell::new(0usize));
    let secrets_wakes = Rc::new(Cell::new(0usize));

    let _subs = cx.update(|cx| {
        let a = agents_wakes.clone();
        let i = intents_wakes.clone();
        let s = secrets_wakes.clone();
        vec![
            cx.observe(&agents_pane, move |_, _| a.set(a.get() + 1)),
            cx.observe(&intents_pane, move |_, _| i.set(i.get() + 1)),
            cx.observe(&secrets_section, move |_, _| s.set(s.get() + 1)),
        ]
    });

    cx.update(|cx| {
        ShellDispatcher::dispatch(&services, Action::SecretsLoaded(design_overview()), cx);
    });
    cx.run_until_parked();

    assert!(
        secrets_wakes.get() > 0,
        "SecretsSection must wake when SecretsState changes"
    );
    assert_eq!(
        agents_wakes.get(),
        0,
        "AgentsPane must NOT wake when SecretsState changes"
    );
    assert_eq!(
        intents_wakes.get(),
        0,
        "IntentsPane must NOT wake when SecretsState changes"
    );
}

#[gpui_kit::test]
fn programs_status_update_wakes_intents_state_not_agents(cx: &mut TestAppContext) {
    let (window, shell) = open_shell(cx, connected_model(vec![agent("Mercury")], Vec::new()));
    render_frame(cx, window);
    let (services, agents_pane) = shell.read_with(cx, |shell, _| {
        (shell.services().clone(), shell.agents_pane().clone())
    });
    let intents_state = services.intents.clone();
    let agents_wakes = Rc::new(Cell::new(0usize));
    let intents_wakes = Rc::new(Cell::new(0usize));
    let _subs = cx.update(|cx| {
        let a = agents_wakes.clone();
        let i = intents_wakes.clone();
        vec![
            cx.observe(&agents_pane, move |_, _| a.set(a.get() + 1)),
            cx.observe(&intents_state, move |_, _| i.set(i.get() + 1)),
        ]
    });
    let ready = || Action::ProgramsLoaded(programs_status(EngineState::Ready));

    cx.update(|cx| ShellDispatcher::dispatch(&services, ready(), cx));
    cx.run_until_parked();
    let after_first = intents_wakes.get();
    assert!(
        after_first > 0,
        "IntentsState must wake when the status changes"
    );
    cx.update(|cx| ShellDispatcher::dispatch(&services, ready(), cx));
    cx.run_until_parked();
    assert_eq!(
        intents_wakes.get(),
        after_first,
        "the same status twice wakes nothing the second time"
    );
    cx.update(|cx| ShellDispatcher::dispatch(&services, Action::ProgramsUnknown, cx));
    cx.run_until_parked();
    assert!(
        intents_wakes.get() > after_first,
        "a dropped status wakes IntentsState"
    );
    cx.update(|cx| assert!(intents_state.read(cx).programs().is_none()));
    assert_eq!(
        agents_wakes.get(),
        0,
        "AgentsPane must NOT wake when the programs status changes"
    );
}

/// A shell opened on a model that already holds the programs status starts
/// with it in the Intents state, as it does the agent defaults.
#[gpui_kit::test]
fn a_shell_opened_on_a_model_with_the_programs_status_starts_with_it(cx: &mut TestAppContext) {
    let mut model = connected_model(Vec::new(), Vec::new());
    model.apply(Action::ProgramsLoaded(programs_status(EngineState::Ready)));
    let (_window, shell) = open_shell(cx, model);
    let intents = shell.read_with(cx, |shell, _| shell.services().intents.clone());
    let held = intents.read_with(cx, |state, _| {
        state.programs().map(|status| status.container_engine.state)
    });
    assert_eq!(held, Some(EngineState::Ready));
}

#[gpui_kit::test]
fn sign_ins_state_update_wakes_only_sign_ins_not_agents_or_intents(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let (window, shell) = open_shell(cx, connected_model(vec![mercury], Vec::new()));
    render_frame(cx, window);

    let (services, agents_pane, intents_pane) = shell.read_with(cx, |shell, _| {
        (
            shell.services().clone(),
            shell.agents_pane().clone(),
            shell.intents_pane().clone(),
        )
    });
    let sign_ins_state = services.sign_ins.clone();

    let agents_wakes = Rc::new(Cell::new(0usize));
    let intents_wakes = Rc::new(Cell::new(0usize));
    let sign_ins_wakes = Rc::new(Cell::new(0usize));

    let _subs = cx.update(|cx| {
        let a = agents_wakes.clone();
        let i = intents_wakes.clone();
        let s = sign_ins_wakes.clone();
        vec![
            cx.observe(&agents_pane, move |_, _| a.set(a.get() + 1)),
            cx.observe(&intents_pane, move |_, _| i.set(i.get() + 1)),
            cx.observe(&sign_ins_state, move |_, _| s.set(s.get() + 1)),
        ]
    });

    for action in [Action::SignInsLoaded(overview(15)), Action::SignInsUnknown] {
        let before = sign_ins_wakes.get();
        cx.update(|cx| ShellDispatcher::dispatch(&services, action, cx));
        cx.run_until_parked();
        assert!(
            sign_ins_wakes.get() > before,
            "SignInsState must wake when it changes"
        );
    }
    cx.update(|cx| {
        assert!(sign_ins_state.read(cx).sign_ins().is_none());
    });

    // What changes nothing wakes nothing: an unknown overview on an empty
    // slice, and the same overview twice.
    let before = sign_ins_wakes.get();
    cx.update(|cx| ShellDispatcher::dispatch(&services, Action::SignInsUnknown, cx));
    cx.run_until_parked();
    assert_eq!(
        sign_ins_wakes.get(),
        before,
        "SignInsUnknown on an empty slice must wake nothing"
    );
    cx.update(|cx| {
        ShellDispatcher::dispatch(&services, Action::SignInsLoaded(overview(15)), cx);
    });
    cx.run_until_parked();
    let after_first = sign_ins_wakes.get();
    assert!(after_first > before, "the first overview wakes");
    cx.update(|cx| {
        ShellDispatcher::dispatch(&services, Action::SignInsLoaded(overview(15)), cx);
    });
    cx.run_until_parked();
    assert_eq!(
        sign_ins_wakes.get(),
        after_first,
        "the same overview twice wakes nothing the second time"
    );

    assert_eq!(
        agents_wakes.get(),
        0,
        "AgentsPane must NOT wake when SignInsState changes"
    );
    assert_eq!(
        intents_wakes.get(),
        0,
        "IntentsPane must NOT wake when SignInsState changes"
    );

    // A program held for its sign-in wakes the Intents pane once; the same
    // overview again wakes nothing; the hold lifted wakes it once; the
    // Agents pane never wakes.
    let mut held_overview = overview(15);
    held_overview.sign_ins.push(common::sign_ins::held(
        common::sign_ins::claude_row(SignInChoice::Machine, &[]),
        SignInHoldReason::SignedOut,
    ));
    let mut lifted = held_overview.clone();
    lifted.sign_ins[0] = common::sign_ins::claude_row(SignInChoice::Machine, &[]);
    for (overview, wakes, why) in [
        (
            held_overview.clone(),
            1,
            "a hold wakes the Intents pane once",
        ),
        (held_overview, 0, "the same hold again wakes nothing"),
        (lifted, 1, "the hold lifted wakes it once"),
    ] {
        let before = intents_wakes.get();
        cx.update(|cx| ShellDispatcher::dispatch(&services, Action::SignInsLoaded(overview), cx));
        cx.run_until_parked();
        assert_eq!(intents_wakes.get() - before, wakes, "{why}");
    }
    assert_eq!(agents_wakes.get(), 0, "AgentsPane never wakes");
}

#[gpui_kit::test]
fn shell_and_settings_and_record_render_emit_zero_child_notifies(cx: &mut TestAppContext) {
    let mercury = agent("Mercury");
    let (window, shell) = open_shell(cx, connected_model(vec![mercury], Vec::new()));
    // Prime initial layout frames before measuring render notifications.
    render_frame(cx, window);
    render_frame(cx, window);

    let notify_count = Rc::new(Cell::new(0usize));
    let _subs = shell.update(cx, |shell, cx| {
        let count = notify_count.clone();
        shell.observe_render_children(move || count.set(count.get() + 1), cx)
    });

    // Clear any initial settle notifications.
    cx.run_until_parked();
    notify_count.set(0);

    // Render multiple frames of Shell + SettingsPane + RecordPanel.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();

    assert_eq!(
        notify_count.get(),
        0,
        "Shell::render / SettingsPane::render / RecordPanel::render must trigger zero child cx.notify()"
    );
}

struct SlotHarness {
    slot: CommandSlot<&'static str>,
    outcomes: Vec<(&'static str, CommandOutcome<u32>)>,
}

impl gpui_kit::Render for SlotHarness {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        gpui_kit::Empty
    }
}

#[gpui_kit::test]
fn command_slot_timed_out_disconnected_and_cancel_ignore_stale_completion(cx: &mut TestAppContext) {
    let (window, harness) = cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(Default::default(), cx, |_, cx| {
            cx.new(|_| SlotHarness {
                slot: CommandSlot::new(),
                outcomes: Vec::new(),
            })
        })
        .unwrap()
    });

    // 1) TimedOut outcome.
    let (_tx1, rx1) = oneshot::channel::<Result<u32, LinkError>>();
    cx.update_window(window, |_, window, cx| {
        harness.update(cx, |this, cx| {
            this.slot.spawn_in(
                |h| &mut h.slot,
                "t1",
                Duration::from_millis(50),
                async move { rx1.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local(),
                window,
                cx,
                |this, key, outcome, _, _| this.outcomes.push((key, outcome)),
            );
        });
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_millis(60));
    cx.run_until_parked();
    harness.read_with(cx, |this, _| {
        assert!(!this.slot.is_busy());
        assert_eq!(this.outcomes.len(), 1);
        assert_eq!(this.outcomes[0].0, "t1");
        assert!(matches!(this.outcomes[0].1, CommandOutcome::TimedOut));
    });

    // 2) Disconnected outcome via give_up().
    let (_tx2, rx2) = oneshot::channel::<Result<u32, LinkError>>();
    cx.update_window(window, |_, window, cx| {
        harness.update(cx, |this, cx| {
            this.slot.spawn_in(
                |h| &mut h.slot,
                "t2",
                Duration::from_secs(30),
                async move { rx2.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local(),
                window,
                cx,
                |this, key, outcome, _, _| this.outcomes.push((key, outcome)),
            );
            assert!(this.slot.give_up());
        });
    })
    .unwrap();
    cx.run_until_parked();
    harness.read_with(cx, |this, _| {
        assert!(!this.slot.is_busy());
        assert_eq!(this.outcomes.len(), 2);
        assert_eq!(this.outcomes[1].0, "t2");
        assert!(matches!(this.outcomes[1].1, CommandOutcome::Disconnected));
    });

    // 3) cancel() drops in-flight wait and ignores late answer.
    let (tx3, rx3) = oneshot::channel::<Result<u32, LinkError>>();
    cx.update_window(window, |_, window, cx| {
        harness.update(cx, |this, cx| {
            this.slot.spawn_in(
                |h| &mut h.slot,
                "t3",
                Duration::from_secs(30),
                async move { rx3.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local(),
                window,
                cx,
                |this, key, outcome, _, _| this.outcomes.push((key, outcome)),
            );
            assert!(this.slot.cancel());
            assert!(!this.slot.is_busy());
        });
    })
    .unwrap();
    let _ = tx3.send(Ok(99));
    cx.run_until_parked();
    harness.read_with(cx, |this, _| {
        assert_eq!(
            this.outcomes.len(),
            2,
            "cancelled CommandSlot must ignore late completions"
        );
    });
}

#[gpui_kit::test]
fn run_sheet_drops_immediately_on_close_and_workspace_switch_cancels_hosted_tasks(
    cx: &mut TestAppContext,
) {
    let tools = Rc::new(FakeTools::default());
    let run = proposed(1, "42");
    let mut model = ShellModel::new();
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model.apply(Action::PluginsLoaded {
        plugins: vec![github_with_actions()],
        tools: Vec::new(),
    });
    model.apply(Action::ActionRunsLoaded {
        newest: vec![run.clone()],
        awaiting: vec![run.clone()],
    });
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            tool_commands: Some(tools.clone()),
            ..Default::default()
        },
        (1200., 800.),
    );
    // Answer ActionRunsWatch's initial two listings (`awaiting` + `newest`) cleanly.
    cx.run_until_parked();
    tools.answer_runs(Ok(vec![run.clone()]));
    tools.answer_runs(Ok(vec![run.clone()]));
    render_frame(cx, window);

    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    cx.update_window(window.into(), |_, window, cx| {
        run_sheet::open(services.clone(), SheetRuns::One(run.id), window, cx);
    })
    .unwrap();
    render_frame(cx, window);

    // Trigger Approve so the command runs on ShellCommandHost.
    cx.update_window(window.into(), |_, window, cx| {
        assert!(window.try_find(RUN_SHEET_ID).is_some());
        window.click(RUN_SHEET_APPROVE_ID, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(tools.sent().len(), 1);
    assert_eq!(cx.read(|cx| services.command_host.read(cx).len()), 1);

    // Close the sheet while the command is still in flight; the modal closes at once.
    cx.update_window(window.into(), |_, window, cx| {
        window.close_dialog(cx);
    })
    .unwrap();
    render_frame(cx, window);
    cx.update_window(window.into(), |_, window, _| {
        assert!(window.try_find(RUN_SHEET_ID).is_none());
    })
    .unwrap();
    // Hosted command stays alive on ShellCommandHost until either completion or shut_down.
    assert_eq!(cx.read(|cx| services.command_host.read(cx).len()), 1);

    // Completing the detached host task dispatches update and removes itself.
    let done_run = approved(run);
    tools.answer_run(Ok(done_run));
    cx.run_until_parked();
    assert!(cx.read(|cx| services.command_host.read(cx).is_empty()));

    // Now test Workspace switch / shut_down cancels in-flight hosted command:
    let run2 = proposed(2, "43");
    cx.update(|cx| {
        ShellDispatcher::dispatch(
            &services,
            Action::ActionRunsUpserted(vec![run2.clone()]),
            cx,
        );
    });
    cx.update_window(window.into(), |_, window, cx| {
        run_sheet::open(services.clone(), SheetRuns::One(run2.id), window, cx);
    })
    .unwrap();
    render_frame(cx, window);
    cx.update_window(window.into(), |_, window, cx| {
        window.click(RUN_SHEET_APPROVE_ID, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| services.command_host.read(cx).len()), 1);

    // Simulate Workspace switch tearing down the old shell.
    shell.update(cx, |shell, cx| shell.shut_down(None, cx));
    cx.run_until_parked();
    assert!(
        cx.read(|cx| services.command_host.read(cx).is_empty()),
        "shut_down / Workspace switch must cancel hosted RunSheet tasks immediately"
    );
}

struct DropSleeper {
    delay: Duration,
    stopped: Arc<AtomicBool>,
}

impl Drop for DropSleeper {
    fn drop(&mut self) {
        std::thread::sleep(self.delay);
        self.stopped.store(true, AtomicOrdering::SeqCst);
    }
}

struct SlowStopRemote {
    config: RemoteConfig,
    delay: Duration,
    stopped: Arc<AtomicBool>,
}

impl Remote for SlowStopRemote {
    fn config(&self) -> &RemoteConfig {
        &self.config
    }

    fn check(&self) -> BoxFuture<'_, Result<CheckReport, RemoteError>> {
        let sleeper = DropSleeper {
            delay: self.delay,
            stopped: self.stopped.clone(),
        };
        Box::pin(async move {
            let _sleeper = sleeper;
            std::future::pending::<Result<CheckReport, RemoteError>>().await
        })
    }

    fn start(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        Box::pin(async { Err(RemoteError::SshTimedOut) })
    }

    fn route(&self) -> BoxFuture<'_, Result<Route, RemoteError>> {
        Box::pin(async { Err(RemoteError::SshTimedOut) })
    }

    fn forward(&self, _: u16) -> BoxFuture<'_, Result<Forward, RemoteError>> {
        Box::pin(async { Err(RemoteError::SshTimedOut) })
    }

    fn copy<'a>(
        &'a self,
        _: &'a Bundle,
        _: &'a DaemonVersion,
        _: &'a (dyn Fn(u64) + Send + Sync),
    ) -> BoxFuture<'a, Result<(), RemoteError>> {
        Box::pin(async { Err(RemoteError::SshTimedOut) })
    }

    fn activate(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
        Box::pin(async { Err(RemoteError::SshTimedOut) })
    }

    fn stop(&self) -> BoxFuture<'_, Result<(), RemoteError>> {
        Box::pin(async { Err(RemoteError::SshTimedOut) })
    }

    fn log(&self) -> BoxFuture<'_, Result<DaemonLog, RemoteError>> {
        Box::pin(async { Err(RemoteError::SshTimedOut) })
    }

    fn check_machine<'a>(
        &'a self,
        _: &'a (dyn Fn() + Send + Sync),
    ) -> BoxFuture<'a, Result<MachineCheck, RemoteError>> {
        Box::pin(async { Err(RemoteError::SshTimedOut) })
    }

    fn ask_running<'a>(
        &'a self,
        _: &'a DaemonInfo,
    ) -> BoxFuture<'a, Result<DaemonVersion, RemoteError>> {
        Box::pin(async { Err(RemoteError::SshTimedOut) })
    }
}

fn slow_link_config(delay: Duration, stopped: Arc<AtomicBool>) -> LinkConfig {
    let remote: Arc<dyn Remote> = Arc::new(SlowStopRemote {
        config: scripted_config(None, None),
        delay,
        stopped,
    });
    LinkConfig::remote(
        remote,
        "slow box".into(),
        smithagents_core::VERSION.to_owned(),
    )
}

#[gpui_kit::test]
fn non_blocking_link_teardown_and_hold_link_off_awaits_stop_s1(cx: &mut TestAppContext) {
    // 1) stop_link does not block the foreground executor while the link thread shuts down.
    let stopped_fast = Arc::new(AtomicBool::new(false));
    let link_cfg1 = slow_link_config(Duration::from_millis(250), stopped_fast.clone());

    let (_window, shell) = open_shell_options(
        cx,
        ShellOptions {
            link: Some(link_cfg1),
            ..Default::default()
        },
        (1200., 800.),
    );
    // Give the link thread a moment to enter `check()`.
    std::thread::sleep(Duration::from_millis(30));
    let services = shell.read_with(cx, |s, _| s.services().clone());

    let start = Instant::now();
    cx.update(|cx| {
        services
            .connection
            .update(cx, |conn, cx| conn.stop_link(cx));
    });
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(120),
        "stop_link blocked main thread for {elapsed:?}"
    );

    // 2) hold_link_off returns immediately on the UI thread, and awaiting its returned
    //    join Task preserves S1 (thread finishes exiting BEFORE task resolves).
    let stopped_s1 = Arc::new(AtomicBool::new(false));
    let link_cfg2 = slow_link_config(Duration::from_millis(250), stopped_s1.clone());

    let (_window2, shell2) = open_shell_options(
        cx,
        ShellOptions {
            link: Some(link_cfg2),
            ..Default::default()
        },
        (1200., 800.),
    );
    std::thread::sleep(Duration::from_millis(30));
    let services2 = shell2.read_with(cx, |s, _| s.services().clone());

    let start_hold = Instant::now();
    let join_task = cx.update(|cx| {
        services2.connection.update(cx, |conn, cx| {
            conn.hold_link_off("Held".into(), &services2, cx)
        })
    });
    assert!(
        start_hold.elapsed() < Duration::from_millis(120),
        "hold_link_off blocked main thread"
    );
    let join_task = join_task.expect("hold_link_off must yield a join Task while link ran");
    let join_done = Rc::new(Cell::new(false));
    cx.update(|cx| {
        let flag = join_done.clone();
        cx.spawn(async move |_| {
            join_task.await;
            flag.set(true);
        })
        .detach();
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    while !join_done.get() && Instant::now() < deadline {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(join_done.get(), "hold_link_off join task did not resolve");
    assert!(
        stopped_s1.load(AtomicOrdering::SeqCst),
        "S1 violated: hold_link_off join Task resolved before link thread finished exiting"
    );
}
