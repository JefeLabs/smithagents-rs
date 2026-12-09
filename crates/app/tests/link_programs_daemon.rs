//! The link's programs status against the real `smithagentsd`, which runs
//! the fake container engine (`--docker-bin`; the real `docker` is never
//! run): each program command reaches its own route, a `programs_updated`
//! after the connect is read again, and the flag the connect leaves decides
//! whether the limits ticks read the status again. A test that needs a read
//! that fails carries the link's requests through a small forwarder that
//! turns the path of the one it names into a path the daemon does not know.

mod common;

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::remote::local_daemon;
use common::{daemon_bin, fake_claude, TestHome};
use smithagents_app::link::{DaemonLink, LinkConfig, ProgramCommands, SignInCommands};
use smithagents_app::model::{Action, Connection};
use smithagents_client::SpawnOptions;
use smithagents_core::agent::{AgentProgram, Isolation};
use smithagents_core::daemon::{lockfile_path, read_lockfile, DaemonInfo};
use smithagents_core::event::EventKind;
use smithagents_core::intent::{AgentDefaults, IsolationSettings};
use smithagents_core::program::{EngineState, ImageState, ProgramsStatus};
use smithagents_test_support::{FakeDocker, FakeDockerCall};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::Receiver;

const WAIT: Duration = Duration::from_secs(20);
const TICK: Duration = Duration::from_millis(100);

/// The config of `tests/link.rs`' `config`: this build's daemon with the
/// stand-in Claude Code, no agy or Codex, the limits read every 100 ms.
fn config(home: &TestHome) -> LinkConfig {
    let mut config = LinkConfig::new(
        home.path().to_owned(),
        daemon_bin().to_owned(),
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
    config.limits_first = TICK;
    config.limits_interval = TICK;
    config
}

/// [`config`] with the daemon's container engine the fake of `engine`.
fn config_with_engine(home: &TestHome, engine: &FakeDocker) -> LinkConfig {
    let mut config = config(home);
    let spawn = config
        .spawn_mut()
        .unwrap_or_else(|| panic!("a local link spawns its daemon"));
    spawn.args.push("--docker-bin".into());
    spawn.args.push(engine.file().into());
    config
}

async fn within<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, fut)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

/// Receives until `pick` returns something.
async fn until<T>(
    rx: &mut Receiver<Action>,
    what: &str,
    mut pick: impl FnMut(&Action) -> Option<T>,
) -> T {
    within(what, async {
        loop {
            let action = rx
                .recv()
                .await
                .unwrap_or_else(|| panic!("the link closed while waiting for {what}"));
            if let Some(found) = pick(&action) {
                return found;
            }
        }
    })
    .await
}

/// Receives up to `Connected`; what the connect said of the programs
/// (`ProgramsLoaded` or `ProgramsUnknown`) is returned.
async fn connect(rx: &mut Receiver<Action>) -> Action {
    let mut programs = None;
    until(rx, "connected", |action| match action {
        Action::ProgramsLoaded(_) | Action::ProgramsUnknown => {
            programs = Some(action.clone());
            None
        }
        Action::ConnectionChanged(Connection::Connected) => Some(()),
        _ => None,
    })
    .await;
    programs.unwrap_or_else(|| panic!("the connect sent no word of the programs"))
}

/// What is already queued.
fn queued(rx: &mut Receiver<Action>) -> Vec<Action> {
    let mut queued = Vec::new();
    while let Ok(action) = rx.try_recv() {
        queued.push(action);
    }
    queued
}

fn loaded(actions: &[Action]) -> usize {
    actions
        .iter()
        .filter(|action| matches!(action, Action::ProgramsLoaded(_)))
        .count()
}

fn image_state(status: &ProgramsStatus) -> Option<ImageState> {
    status
        .container_engine
        .image
        .as_ref()
        .map(|image| image.state)
}

fn builds(engine: &FakeDocker) -> usize {
    engine
        .calls()
        .iter()
        .filter(|call: &&FakeDockerCall| call.args.first().map(String::as_str) == Some("build"))
        .count()
}

/// Defaults that choose Container, so the engine is wanted.
fn container_defaults() -> AgentDefaults {
    AgentDefaults {
        isolation: IsolationSettings {
            default: Isolation::Container,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    }
}

/// Check checks and never builds; Build image builds and never only checks.
/// Each answer is also sent to the app as `ProgramsLoaded`.
#[tokio::test]
async fn each_program_command_reaches_its_own_route() {
    let home = TestHome::new();
    let engine = FakeDocker::new(&home.scratch().join("engine"));
    let (link, mut rx) =
        DaemonLink::start(config_with_engine(&home, &engine)).unwrap_or_else(|e| panic!("{e}"));
    connect(&mut rx).await;
    within(
        "the defaults set",
        link.set_agent_defaults(container_defaults()),
    )
    .await
    .unwrap_or_else(|e| panic!("the defaults: {e}"));

    let checked = within("the check", link.check_programs())
        .await
        .unwrap_or_else(|e| panic!("the check: {e}"));
    assert_eq!(checked.container_engine.state, EngineState::Ready);
    assert_ne!(image_state(&checked), Some(ImageState::Building));
    assert!(
        !engine.calls().is_empty(),
        "a Check that runs nothing is no Check"
    );
    assert_eq!(builds(&engine), 0, "a Check never starts a build");
    until(&mut rx, "the check's answer", |action| match action {
        Action::ProgramsLoaded(status) if status == &checked => Some(()),
        _ => None,
    })
    .await;

    let building = within("the build", link.build_container_image())
        .await
        .unwrap_or_else(|e| panic!("the build: {e}"));
    assert_eq!(
        image_state(&building),
        Some(ImageState::Building),
        "a Build image answers with the image building"
    );
    until(&mut rx, "the build's answer", |action| match action {
        Action::ProgramsLoaded(status) if status == &building => Some(()),
        _ => None,
    })
    .await;
    // The build ends before the home is dropped: the image is present.
    until(&mut rx, "the image built", |action| match action {
        Action::ProgramsLoaded(status) if image_state(status) == Some(ImageState::Present) => {
            Some(())
        }
        _ => None,
    })
    .await;
    assert_eq!(builds(&engine), 1, "the build was started once");
}

/// A `programs_updated` that comes after the connect makes the link read the
/// status again, and the app receives it.
#[tokio::test]
async fn a_programs_updated_after_the_connect_brings_the_status_again() {
    let home = TestHome::new();
    let engine = FakeDocker::new(&home.scratch().join("engine"));
    let mut cfg = config_with_engine(&home, &engine);
    // No limits tick reads the status: only the event can.
    cfg.limits_first = Duration::from_secs(3600);
    cfg.limits_interval = Duration::from_secs(3600);
    let (link, mut rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("{e}"));
    let at_connect = connect(&mut rx).await;
    let Action::ProgramsLoaded(first) = at_connect else {
        panic!("the connect did not read the programs: {at_connect:?}");
    };
    assert_eq!(
        first.container_engine.state,
        EngineState::Unknown,
        "nothing wants the engine yet"
    );
    within(
        "the defaults set",
        link.set_agent_defaults(container_defaults()),
    )
    .await
    .unwrap_or_else(|e| panic!("the defaults: {e}"));
    let info = read_lockfile(home.path())
        .unwrap_or_else(|e| panic!("the lockfile: {e}"))
        .unwrap_or_else(|| panic!("the daemon wrote no lockfile"));
    // Another client's Check: the status changes and the daemon says so.
    smithagents_client::Client::new(&info)
        .check_programs()
        .await
        .unwrap_or_else(|e| panic!("the check: {e}"));
    let mut event = false;
    let again = until(&mut rx, "the status read again", |action| match action {
        Action::Event(e) if matches!(e.kind, EventKind::ProgramsUpdated {}) => {
            event = true;
            None
        }
        Action::ProgramsLoaded(status)
            if event && status.container_engine.state == EngineState::Ready =>
        {
            Some(status.clone())
        }
        _ => None,
    })
    .await;
    assert_eq!(again.container_engine.state, EngineState::Ready);
}

/// A status the connect read is not read again by the limits ticks.
#[tokio::test]
async fn a_status_that_is_known_is_not_read_again_on_the_ticks() {
    let home = TestHome::new();
    let (_link, mut rx) = DaemonLink::start(config(&home)).unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(connect(&mut rx).await, Action::ProgramsLoaded(_)));
    let mut ticks = 0;
    let mut reads = 0;
    until(&mut rx, "three limits reads", |action| {
        match action {
            Action::LimitsLoaded(_) => ticks += 1,
            Action::ProgramsLoaded(_) => reads += 1,
            _ => {}
        }
        (ticks == 3).then_some(())
    })
    .await;
    assert_eq!(reads, 0, "the ticks read a status the app already holds");
}

/// A forwarder between the link and a daemon of this computer. While the
/// flag of a route is set, a request for it is changed on its way (one
/// letter of its path, so its length stays) into one the daemon answers
/// with an error. Everything else, the events socket too, passes as it is.
struct Breaker {
    port: u16,
    programs: Arc<AtomicBool>,
    sign_ins: Arc<AtomicBool>,
}

impl Breaker {
    async fn start(to: u16, programs: bool, sign_ins: bool) -> Breaker {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap_or_else(|e| panic!("could not listen: {e}"));
        let port = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("no address: {e}"))
            .port();
        let breaker = Breaker {
            port,
            programs: Arc::new(AtomicBool::new(programs)),
            sign_ins: Arc::new(AtomicBool::new(sign_ins)),
        };
        let (programs, sign_ins) = (breaker.programs.clone(), breaker.sign_ins.clone());
        tokio::spawn(async move {
            while let Ok((local, _)) = listener.accept().await {
                tokio::spawn(carry(local, to, programs.clone(), sign_ins.clone()));
            }
        });
        breaker
    }
}

/// `text` with each `from` in it turned into `into` (the same length).
fn changed(text: &mut [u8], from: &[u8], into: &[u8]) {
    let mut at = 0;
    while at + from.len() <= text.len() {
        if &text[at..at + from.len()] == from {
            text[at..at + from.len()].copy_from_slice(into);
            at += from.len();
        } else {
            at += 1;
        }
    }
}

async fn carry(local: TcpStream, to: u16, programs: Arc<AtomicBool>, sign_ins: Arc<AtomicBool>) {
    let Ok(upstream) = TcpStream::connect(("127.0.0.1", to)).await else {
        return;
    };
    let (mut from_link, mut to_link) = local.into_split();
    let (mut from_daemon, mut to_daemon) = upstream.into_split();
    let up = async move {
        let mut buf = vec![0u8; 16 * 1024];
        while let Ok(n) = from_link.read(&mut buf).await {
            if n == 0 {
                break;
            }
            if programs.load(Ordering::Acquire) {
                changed(&mut buf[..n], b"GET /v1/programs ", b"GET /v1/programz ");
            }
            if sign_ins.load(Ordering::Acquire) {
                changed(&mut buf[..n], b"GET /v1/sign-ins ", b"GET /v1/sign-inz ");
            }
            if to_daemon.write_all(&buf[..n]).await.is_err() {
                break;
            }
        }
        let _ = to_daemon.shutdown().await;
    };
    let down = async move {
        let _ = tokio::io::copy(&mut from_daemon, &mut to_link).await;
        let _ = to_link.shutdown().await;
    };
    tokio::join!(up, down);
}

/// A config for a link that reaches the daemon `runs` started through
/// `breaker`: its home holds a lockfile that names the forwarder.
fn config_through(breaker: &Breaker, info: &DaemonInfo, runs: &TestHome) -> (TestHome, LinkConfig) {
    let home = TestHome::new();
    let lockfile = lockfile_path(home.path());
    let run = lockfile
        .parent()
        .unwrap_or_else(|| panic!("a lockfile has a folder"))
        .to_owned();
    std::fs::create_dir_all(&run).unwrap_or_else(|e| panic!("could not make the run folder: {e}"));
    std::fs::hard_link(
        runs.path().join("run").join("daemon.lock"),
        home.path().join("run").join("daemon.lock"),
    )
    .unwrap_or_else(|e| panic!("could not link the daemon's lock: {e}"));
    let through = DaemonInfo {
        port: breaker.port,
        ..info.clone()
    };
    let text = serde_json::to_string(&through).unwrap_or_else(|e| panic!("the lockfile: {e}"));
    std::fs::write(&lockfile, text).unwrap_or_else(|e| panic!("could not write the lockfile: {e}"));
    let cfg = config(&home);
    (home, cfg)
}

/// A status the connect could not read is read again by the ticks until it
/// comes, and then it is sent.
#[tokio::test]
async fn a_status_that_is_not_known_is_read_again_on_the_ticks() {
    let runs = TestHome::new();
    let info = local_daemon(&runs).await;
    let breaker = Breaker::start(info.port, true, false).await;
    let (_home, cfg) = config_through(&breaker, &info, &runs);
    let (_link, mut rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(connect(&mut rx).await, Action::ProgramsUnknown);

    // The reads that fail send nothing, whatever the ticks do.
    tokio::time::sleep(TICK * 5).await;
    assert_eq!(loaded(&queued(&mut rx)), 0);

    breaker.programs.store(false, Ordering::Release);
    let status = until(
        &mut rx,
        "the status read on a tick",
        |action| match action {
            Action::ProgramsLoaded(status) => Some(status.clone()),
            _ => None,
        },
    )
    .await;
    assert_eq!(status.container_engine.state, EngineState::Unknown);
}

/// Try again marks the programs status known (its ticks stop), and does not
/// mark what the sign-ins' flag holds.
#[tokio::test]
async fn try_again_marks_the_programs_status_known() {
    let runs = TestHome::new();
    let info = local_daemon(&runs).await;
    let breaker = Breaker::start(info.port, true, true).await;
    let (_home, cfg) = config_through(&breaker, &info, &runs);
    let (link, mut rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(connect(&mut rx).await, Action::ProgramsUnknown);

    let answered = within("Try again", link.try_again(AgentProgram::ClaudeCode))
        .await
        .unwrap_or_else(|e| panic!("Try again: {e}"));
    assert_eq!(
        loaded(&queued(&mut rx)),
        1,
        "the answer is sent as ProgramsLoaded"
    );
    // Ticks go on, and the status is known now, so none reads it again; the
    // route stays broken a while, so that a read that is wrongly made is not
    // seen yet, then it is let through. The sign-ins route is let through
    // with it: its overview was never read, so the ticks must still read it.
    tokio::time::sleep(TICK * 5).await;
    assert_eq!(loaded(&queued(&mut rx)), 0);
    breaker.programs.store(false, Ordering::Release);
    breaker.sign_ins.store(false, Ordering::Release);
    tokio::time::sleep(TICK * 8).await;
    let later = queued(&mut rx);
    assert_eq!(
        loaded(&later),
        0,
        "the ticks read a status Try again had answered: {answered:?}"
    );
    assert!(
        later
            .iter()
            .any(|action| matches!(action, Action::SignInsLoaded(_))),
        "Try again marked the sign-ins overview known, which it never read"
    );
}
