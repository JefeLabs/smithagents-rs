//! What the app logs over a whole run on another machine, at every level:
//! nothing the machine said and nothing the owner typed. Not a runtime's
//! name, a Workspace's name, a destination, a host, a folder, an `os`, an
//! `arch`, a login shell, a tool's line, an entry's name, a daemon log's
//! line, a status's text, a sentence the page showed, the daemon's token or
//! its certificate's fingerprint.
//!
//! Headless (`#[gpui_kit::test]`): no real window. Three parts, in one root:
//!
//! 1. `fake-ssh` with THIS build's daemon on a fake remote machine
//!    (`FakeRemote::without_daemon`, a bundle of this daemon): the New form's
//!    check, Create, Install's question and its steps (copy, activation),
//!    "Connect" through the link opened again, Show daemon log, Restart.
//! 2. A second runtime at the same place whose SSH configuration says it is
//!    reached through another machine: its link takes the SSH port-forward.
//! 3. A scripted `Remote` whose answers carry marked words: a run that is
//!    refused (a newer daemon), one that fails at each step, a Cancel, a
//!    daemon that does not answer and its second question, the daemon's log
//!    from the menu and from a failed start, and a link that never gets
//!    through.
//!
//! The real `ssh` is never run, and no daemon of this computer's own is
//! reached: the daemon is the fake remote's, started by the bundle's wrapper
//! with both guard switches and the stand-in flags, and a guard stops it
//! when dropped, whatever the test's ending. The app home is a scratch
//! folder.
//!
//! A test binary of its own, with one test: the runner and the link log
//! from threads of their own, so the capture is the process's global
//! subscriber, and `tracing` keeps, for each log line, one record of whether
//! anyone wants it, shared by every thread. The capture is proved before it
//! is trusted: a line of this thread, of a thread spawned here, of the
//! runner's thread and of the link's thread must each be in it. No failure
//! message here prints the log: it is what is searched.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::RefCell;
use std::fs;
use std::io::Write as _;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::page::{
    choose_in_menu, click, dialog_open, drawn, fill, label, name, open_id, open_runtime_menu,
    open_with, press, shell_state, until,
};
use common::remote::{scripted_config, Asked, FakeRemote, ScriptedRemote};
use common::root::offline_shells;
use common::ui::allow_link_threads;
use gpui_kit::base::Root;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use serde_json::json;
use smithagents_app::app_lock::AppLock;
use smithagents_app::app_root::{AppRoot, RemoteFactory, RemoteOptions, ShellFactory};
use smithagents_app::link::LinkConfig;
use smithagents_app::model::{Connection, ShellModel};
use smithagents_app::shell::ShellOptions;
use smithagents_app::view_models::StatusMessage;
use smithagents_app::views::workspaces::{
    check_line_id, log_line_id, step_row_id, ADDRESS_INPUT_ID, CANCEL_COPY_ID, CHECK_BUTTON_ID,
    CHECK_RUNNING_ID, CREATE_ID, DAEMON_QUESTION_CANCEL_ID, DAEMON_QUESTION_CONFIRM_ID,
    DAEMON_QUESTION_TEXT_ID, DAEMON_QUESTION_TITLE_ID, DESTINATION_INPUT_ID, HOME_INPUT_ID,
    HTTPS_PORT_INPUT_ID, LISTEN_INPUT_ID, LOG_CAPTION_ID, LOG_ID, LOG_TITLE_ID, NAME_INPUT_ID,
    NEW_WORKSPACE_ID, PANEL_CLOSE_ID, RUNTIME_NAME_INPUT_ID, STEPS_ENDING_ID, STEPS_ID,
    STEPS_LOG_ID, STEPS_TITLE_ID, WHERE_SSH_ID,
};
use smithagents_app::workspace_vm::runtime_in_sentence;
use smithagents_app::workspaces::{Place, SshRuntime, WorkspaceId};
use smithagents_client::remote::{
    BinFolder, BinOthers, BundleRoots, DaemonFound, DaemonLog, ForwardReason, MachineCheck,
    OwnDaemon, PathInUse, Remote, RemoteError, SshRemote, Tool, ToolFound, Tools,
};
use smithagents_core::daemon::{read_lockfile, DaemonInfo, DaemonToken, DaemonVersion};
use smithagents_test_support::{
    machine_check, no_mise_installed, no_program_looked_up, stop_a_starting_daemon, stop_daemon,
    Captured,
};

/// The Workspace of part 2, in the list this test writes: its runtime is at
/// the place of part 1's, with no address typed.
const SECOND: &str = "3f5a7c9e-1b2d-4e6f-8a0b-2c4d6e8f0a1b";
/// The Workspace of part 3: its runtime is reached with the SSH port
/// [`SCRIPTED_PORT`], which the factories here give the scripted machine.
const THIRD: &str = "5b7d9f1a-3c4e-4a6b-9c0d-4e6f8a0b2c3d";
/// The SSH port of the scripted machine's runtime.
const SCRIPTED_PORT: u16 = 2222;

/// What `ssh` says last when it is refused.
const SSH_LINE: &str = "dev@logged-host.example: Permission denied (publickey).";
/// The token of the scripted machine's daemon.
const SCRIPTED_TOKEN: &str = "logged-token-of-the-scripted-daemon";

/// What the page showed that only this run could say: each sentence of 20
/// characters or more. A shorter text is one of the product's own fixed
/// words ("Connected", "SSH port-forward", "Already installed"), which a
/// log line may hold too.
#[derive(Default)]
struct Shown(RefCell<Vec<String>>);

impl Shown {
    fn note(&self, text: impl AsRef<str>) {
        let text = text.as_ref().trim();
        if text.chars().count() >= 20 {
            self.0.borrow_mut().push(text.to_owned());
        }
    }

    /// A step row's name, `<label>: <state>[, <text>]`: its text.
    fn note_row(&self, row: &str) {
        if let Some((_, text)) = row.split_once(", ") {
            self.note(text);
        }
    }
}

/// Stops the daemon of `home`, the fake remote's folder, when dropped,
/// whatever the test's ending: first every later `ssh` call fails and runs
/// nothing, so no link still alive starts it again, then the one its
/// lockfile names is stopped, and one still starting; then it fails if that
/// daemon looked an agent program up or began to install mise. Only a
/// process that is that folder's daemon is ever signalled.
struct StopsTheDaemon {
    home: PathBuf,
    control_dir: PathBuf,
}

impl Drop for StopsTheDaemon {
    fn drop(&mut self) {
        let _ = fs::write(self.control_dir.join("fail"), "255\nthe test has ended\n");
        stop_daemon(&self.home);
        stop_a_starting_daemon(&self.home);
        let log = self.home.join("run").join("daemon.log");
        no_program_looked_up(&log);
        no_mise_installed(&log);
    }
}

fn second() -> WorkspaceId {
    WorkspaceId::parse(SECOND).unwrap()
}

fn third() -> WorkspaceId {
    WorkspaceId::parse(THIRD).unwrap()
}

/// A port of 127.0.0.1 that nothing listens on now.
fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.local_addr().unwrap().port()
}

/// The lockfile of the scripted machine's daemon.
fn scripted_daemon() -> DaemonInfo {
    DaemonInfo {
        pid: 4242,
        port: 7000,
        token: DaemonToken::new(SCRIPTED_TOKEN),
        version: "0.2.0".to_owned(),
        tls: None,
    }
}

fn this() -> DaemonVersion {
    DaemonVersion::this_build()
}

fn older() -> DaemonVersion {
    DaemonVersion {
        protocol: this().protocol - 1,
        ..this()
    }
}

fn newer() -> DaemonVersion {
    DaemonVersion {
        protocol: this().protocol + 1,
        ..this()
    }
}

/// A check of the scripted machine whose every word of its own is marked:
/// its kind, its folders, its login shell and its tools' lines.
fn marked_check(daemon: DaemonFound, running: Option<DaemonInfo>) -> MachineCheck {
    let mut check = machine_check(daemon, running);
    check.check.os = "loggedos".to_owned();
    check.check.arch = "loggedarch".to_owned();
    check.check.user_home = Some("/path/to/logged-user-home".to_owned());
    check.check.home = "/path/to/logged-user-home/logged-folder".to_owned();
    check.machine.login_shell = Some("/bin/loggedsh".to_owned());
    let found = |path: &str, line: &str| ToolFound {
        path: path.to_owned(),
        version_line: Some(line.to_owned()),
    };
    check.tools = Ok(Tools::default()
        .with(
            Tool::Git,
            found("/path/to/logged-tools/git", "logged-tool 1.2.3"),
        )
        .with(
            Tool::ClaudeCode,
            found("/path/to/logged-tools/claude", "logged-tool 4.5.6"),
        ));
    check
}

/// The log the scripted machine's daemon wrote.
fn marked_log() -> DaemonLog {
    DaemonLog {
        lines: vec![
            "logged daemon line one".into(),
            "logged daemon line two".into(),
        ],
        bytes: Some(46),
    }
}

/// The question shown: its title and its text, both noted.
fn question(cx: &mut TestAppContext, window: WindowHandle<Root>, shown: &Shown) -> String {
    assert!(dialog_open(cx, window), "a question is asked");
    let title = label(cx, window, DAEMON_QUESTION_TITLE_ID);
    let text = label(cx, window, DAEMON_QUESTION_TEXT_ID);
    shown.note(&title);
    shown.note(&text);
    text
}

/// Every row of the steps shown, each as its name says it, on a fresh frame.
fn row_names(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let mut rows = Vec::new();
    for row in 0.. {
        if !drawn(cx, window, step_row_id(row)) {
            break;
        }
        rows.push(name(cx, window, step_row_id(row)));
    }
    rows
}

/// Whether the steps shown have ended: their Close is drawn.
fn ended(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    drawn(cx, window, STEPS_ID) && drawn(cx, window, PANEL_CLOSE_ID)
}

/// Notes what the steps shown say: their title, each row's text and the
/// ending. Returns the rows.
fn note_steps(cx: &mut TestAppContext, window: WindowHandle<Root>, shown: &Shown) -> Vec<String> {
    shown.note(label(cx, window, STEPS_TITLE_ID));
    let rows = row_names(cx, window);
    for row in &rows {
        shown.note_row(row);
    }
    if drawn(cx, window, STEPS_ENDING_ID) {
        shown.note(label(cx, window, STEPS_ENDING_ID));
    }
    rows
}

/// Chooses `item` in the menu of Workspace `id`'s runtime.
fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId, item: &str) {
    open_runtime_menu(cx, window, id);
    choose_in_menu(cx, window, item);
}

/// Opens Workspace `id` as the root does, the page staying shown.
fn open_workspace(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    id: &WorkspaceId,
) {
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.open_workspace(id, window, cx))
    })
    .unwrap();
    cx.run_until_parked();
}

/// The log's lines shown, each as its name says it, all noted.
fn note_log(cx: &mut TestAppContext, window: WindowHandle<Root>, shown: &Shown) -> Vec<String> {
    shown.note(label(cx, window, LOG_TITLE_ID));
    shown.note(name(cx, window, LOG_CAPTION_ID));
    let mut lines = Vec::new();
    for line in 0.. {
        if !drawn(cx, window, log_line_id(line)) {
            break;
        }
        lines.push(name(cx, window, log_line_id(line)));
    }
    for line in &lines {
        shown.note(line);
    }
    lines
}

/// How this test's root reaches a machine, and its shells' links: the
/// scripted machine for the runtime whose SSH port is [`SCRIPTED_PORT`]
/// (`runs` for the page's operations, `link` for its link), `fake-ssh`
/// (`ssh_program`) for every other one. A runtime on this computer gets no
/// link: no daemon of this computer's is ever started.
fn factories(
    home: &Path,
    ssh_program: &Path,
    bundles: BundleRoots,
    runs: &Arc<ScriptedRemote>,
    link: &Arc<ScriptedRemote>,
) -> (RemoteOptions, ShellFactory) {
    let reach = {
        let (program, runs) = (ssh_program.to_owned(), runs.clone());
        move |ssh: &SshRuntime| -> Arc<dyn Remote> {
            if ssh.port == Some(SCRIPTED_PORT) {
                runs.clone()
            } else {
                Arc::new(SshRemote::new(ssh.remote_config(&program)))
            }
        }
    };
    let remotes: RemoteFactory = Box::new(reach);
    let (mut offline, _) = offline_shells(home, |_| vec![]);
    let (program, link_remote) = (ssh_program.to_owned(), link.clone());
    let shells: ShellFactory = Box::new(move |workspace, runtime, folder| {
        let link = Some(runtime).and_then(|runtime| {
            let Place::Ssh(ssh) = &runtime.place else {
                return None;
            };
            let remote: Arc<dyn Remote> = if ssh.port == Some(SCRIPTED_PORT) {
                link_remote.clone()
            } else {
                Arc::new(SshRemote::new(ssh.remote_config(&program)))
            };
            let mut link = LinkConfig::remote(
                remote,
                runtime_in_sentence(runtime),
                DaemonVersion::this_build().version,
            );
            link.backoff_min = Duration::from_millis(50);
            link.backoff_max = Duration::from_millis(200);
            link.refused_backoff_min = Duration::from_millis(50);
            link.refused_backoff_max = Duration::from_millis(200);
            Some(link)
        });
        let offline = offline(workspace, runtime, folder);
        if link.is_none() {
            return offline;
        }
        ShellOptions {
            model: ShellModel::new(),
            link,
            ..offline
        }
    });
    (RemoteOptions { remotes, bundles }, shells)
}

/// Whether the open shell's link is connected.
fn connected(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> bool {
    shell_state(cx, root).read_with(cx, |state, _| {
        state.model().connection() == Connection::Connected
    })
}

/// What the banner of the open shell says, noted; nothing when it has none.
fn note_banner(cx: &mut TestAppContext, root: &Entity<AppRoot>, shown: &Shown) {
    if let Some(banner) = shell_state(cx, root).read_with(cx, |state, _| state.banner()) {
        shown.note(banner.text);
    }
}

/// The token and the fingerprint's digits of the daemon running in `home`.
fn secrets_of(home: &Path) -> Vec<String> {
    let info = read_lockfile(home).unwrap().expect("a daemon runs there");
    let tls = info.tls.as_ref().expect("it serves HTTPS");
    let digits = tls.fingerprint.as_str()["sha256:".len()..].to_owned();
    let token = info.token.expose().to_owned();
    assert!(token.len() >= 32 && digits.len() == 64);
    vec![token, digits]
}

/// Part 1: over `fake-ssh`, with this build's daemon. Returns the new
/// Workspace's id.
fn the_real_daemon(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    daemon_home: &Path,
    shown: &Shown,
    secrets: &mut Vec<String>,
) -> WorkspaceId {
    // The New form, every field the owner types marked, the daemon's HTTPS
    // listener on 127.0.0.1 alone, at a port that is free now.
    let port = free_port();
    click(cx, window, NEW_WORKSPACE_ID);
    click(cx, window, WHERE_SSH_ID);
    fill(cx, window, NAME_INPUT_ID, "logged workspace name");
    fill(cx, window, RUNTIME_NAME_INPUT_ID, "logged runtime name");
    fill(cx, window, DESTINATION_INPUT_ID, "dev@logged-host.example");
    fill(cx, window, HOME_INPUT_ID, "~/logged-folder");
    fill(cx, window, HTTPS_PORT_INPUT_ID, &port.to_string());
    fill(cx, window, LISTEN_INPUT_ID, "127.0.0.1");
    fill(cx, window, ADDRESS_INPUT_ID, "127.0.0.1");

    // Its check of the machine: the lines it shows.
    click(cx, window, CHECK_BUTTON_ID);
    until(cx, "the form's check", |cx| {
        drawn(cx, window, check_line_id(0, 0)) && !drawn(cx, window, CHECK_RUNNING_ID)
    });
    for section in 0.. {
        if !drawn(cx, window, check_line_id(section, 0)) {
            break;
        }
        for line in 0.. {
            if !drawn(cx, window, check_line_id(section, line)) {
                break;
            }
            shown.note(name(cx, window, check_line_id(section, line)));
        }
    }

    // Create saves and opens it: its link finds no daemon there and stops.
    // Then Install's question, and its steps.
    click(cx, window, CREATE_ID);
    let new = open_id(cx, root);
    assert!(!new.is_local(), "created and opened");
    let text = question(cx, window, shown);
    assert!(text.contains("~/logged-folder"), "the folder is named");
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the install's check", |cx| {
        row_names(cx, window)
            .get(1)
            .is_some_and(|row| !row.ends_with("pending") && !row.contains(": running"))
    });
    until(cx, "the install's copy", |cx| {
        ended(cx, window) || row_names(cx, window)[2].starts_with("Copy the daemon: done")
    });
    until(cx, "the install's start", |cx| ended(cx, window));
    until(cx, "the link opened again to connect", |cx| {
        row_names(cx, window)[4].starts_with("Connect: done")
    });
    let rows = note_steps(cx, window, shown);
    assert_eq!(rows[3], "Start the daemon: done", "it was installed");
    assert_eq!(rows[4], format!("Connect: done, HTTPS, port {port}"));
    assert!(connected(cx, root));
    secrets.extend(secrets_of(daemon_home));

    // Its log, with a line this test adds to the fake machine's file.
    fs::OpenOptions::new()
        .append(true)
        .open(daemon_home.join("run").join("daemon.log"))
        .unwrap()
        .write_all(b"logged daemon line of the real daemon\n")
        .unwrap();
    choose(cx, window, &new, "Show daemon log");
    until(cx, "the real daemon's log", |cx| drawn(cx, window, LOG_ID));
    let lines = note_log(cx, window, shown);
    assert!(
        lines
            .iter()
            .any(|line| line == "logged daemon line of the real daemon"),
        "the log's lines were read from the machine"
    );
    click(cx, window, PANEL_CLOSE_ID);

    // A Restart: its link is held off, then opened again, and connects to
    // the daemon started in its place.
    choose(cx, window, &new, "Restart daemon…");
    question(cx, window, shown);
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the restart", |cx| ended(cx, window));
    until(cx, "the link opened again after the restart", |cx| {
        row_names(cx, window)
            .last()
            .is_some_and(|row| row.starts_with("Connect: done"))
    });
    let rows = note_steps(cx, window, shown);
    assert_eq!(rows[2], "Start the daemon: done", "it was restarted");
    secrets.extend(secrets_of(daemon_home));
    click(cx, window, PANEL_CLOSE_ID);
    new
}

/// Part 2: the second runtime, at the same place, whose SSH configuration
/// says it is reached through another machine: its link's path is the SSH
/// port-forward, with the host that configuration names.
fn the_port_forward(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    shown: &Shown,
) {
    open_workspace(cx, window, root, &second());
    assert_eq!(open_id(cx, root), second());
    until(cx, "the second runtime's link", |cx| connected(cx, root));
    let path = shell_state(cx, root).read_with(cx, |state, _| state.model().data_path().cloned());
    assert_eq!(
        path,
        Some(PathInUse::PortForward(ForwardReason::Proxied {
            host: "logged-address.example".into()
        }))
    );
    note_banner(cx, root, shown);
}

/// One run of part 3: `item` of the scripted runtime's menu, its question
/// confirmed, waited for until its steps have ended after the machine's
/// `checks`th check. Returns the rows.
fn scripted_run(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    scripted: &Arc<ScriptedRemote>,
    shown: &Shown,
    item: &str,
    checks: usize,
) -> Vec<String> {
    choose(cx, window, &third(), item);
    question(cx, window, shown);
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the scripted steps to end", |cx| {
        scripted.times(Asked::CheckMachine) == checks && ended(cx, window)
    });
    note_steps(cx, window, shown)
}

/// Part 3: the scripted machine, whose every answer is marked.
fn the_scripted_machine(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    root: &Entity<AppRoot>,
    scripted: &Arc<ScriptedRemote>,
    shown: &Shown,
) {
    // Its Workspace is open, and its link never gets through: SSH refuses
    // the key, with a line that names a user and a host.
    open_workspace(cx, window, root, &third());
    assert_eq!(open_id(cx, root), third());
    let refused = |cx: &mut TestAppContext| {
        shell_state(cx, root).read_with(cx, |state, _| {
            state
                .banner()
                .is_some_and(|banner| banner.text.contains("logged-host"))
        })
    };
    until(cx, "the scripted link's failure", refused);
    note_banner(cx, root, shown);
    // A status that names what the owner typed, as a view sets one.
    shell_state(cx, root).update(cx, |state, cx| {
        state.set_status(
            StatusMessage::error("logged status text about logged runtime name"),
            cx,
        )
    });
    shown.note("logged status text about logged runtime name");

    let running = Some(scripted_daemon());
    let ssh_refused = || RemoteError::SshFailed {
        last_line: SSH_LINE.into(),
    };

    // Refused: the daemon running there is newer.
    scripted.answer_machine_checks(vec![Ok(marked_check(
        DaemonFound::Missing,
        running.clone(),
    ))]);
    scripted.answer_running(vec![Ok(newer())]);
    let rows = scripted_run(cx, window, scripted, shown, "Reinstall daemon…", 1);
    assert!(rows[1].starts_with("Check the machine: failed, "));

    // It fails at "Connect over SSH".
    scripted.answer_machine_checks(vec![Err(ssh_refused())]);
    let rows = scripted_run(cx, window, scripted, shown, "Upgrade…", 2);
    assert!(rows[0].starts_with("Connect over SSH: failed, "));
    assert!(rows[0].contains("logged-host"), "ssh's line is shown");

    // At "Check the machine": the question to the daemon running there
    // fails over SSH.
    scripted.answer_machine_checks(vec![Ok(marked_check(
        DaemonFound::Found(this()),
        running.clone(),
    ))]);
    scripted.answer_running(vec![Err(ssh_refused())]);
    let rows = scripted_run(cx, window, scripted, shown, "Restart daemon…", 3);
    assert!(rows[1].starts_with("Check the machine: failed, "));
    assert!(rows[1].contains("logged-host"), "ssh's line is shown");

    // At "Copy the daemon": a stray entry in the daemon's bin.
    let mut stray = marked_check(DaemonFound::Missing, None);
    stray.machine.bin = Some(BinFolder::NotOurs);
    stray.machine.bin_others = Some(BinOthers {
        has_daemon: true,
        names: vec!["logged-entry".into()],
        count: 1,
    });
    scripted.answer_machine_checks(vec![Ok(stray)]);
    let rows = scripted_run(cx, window, scripted, shown, "Upgrade…", 4);
    assert!(rows[1].contains("Loggedos") || rows[1].contains("loggedos"));
    assert!(rows[2].starts_with("Copy the daemon: failed, "));
    assert!(rows[2].contains("logged-entry"), "the entry is named");

    // At "Start the daemon", with the last line of the daemon's log; then
    // its log, from the failed row.
    scripted.answer_machine_checks(vec![Ok(marked_check(
        DaemonFound::Found(this()),
        running.clone(),
    ))]);
    scripted.answer_running(vec![Ok(this())]);
    scripted.answer_copies(vec![Ok(())]);
    scripted.answer_activates(vec![Err(RemoteError::DidNotStart {
        exit: Some(1),
        log: vec!["logged daemon line of the start".into()],
    })]);
    scripted.answer_logs(vec![Ok(marked_log())]);
    let rows = scripted_run(cx, window, scripted, shown, "Reinstall daemon…", 5);
    assert!(rows[3].starts_with("Start the daemon: failed, "));
    assert!(rows[3].contains("logged daemon line of the start"));
    click(cx, window, STEPS_LOG_ID);
    until(cx, "the log from the failed start", |cx| {
        drawn(cx, window, LOG_ID)
    });
    assert_eq!(
        note_log(cx, window, shown),
        ["logged daemon line one", "logged daemon line two"]
    );
    click(cx, window, PANEL_CLOSE_ID);
    click(cx, window, PANEL_CLOSE_ID);
    // And from the runtime's menu.
    choose(cx, window, &third(), "Show daemon log");
    until(cx, "the log from the menu", |cx| drawn(cx, window, LOG_ID));
    assert_eq!(note_log(cx, window, shown).len(), 2);
    click(cx, window, PANEL_CLOSE_ID);

    // A Cancel while the copy runs.
    scripted.answer_machine_checks(vec![Ok(marked_check(
        DaemonFound::Found(older()),
        running.clone(),
    ))]);
    scripted.answer_running(vec![Ok(older())]);
    scripted.answer_activates(vec![Ok(scripted_daemon())]);
    let release = scripted.hold(Asked::Copy);
    choose(cx, window, &third(), "Upgrade…");
    question(cx, window, shown);
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the copy runs", |cx| drawn(cx, window, CANCEL_COPY_ID));
    click(cx, window, CANCEL_COPY_ID);
    until(cx, "the cancelled steps to end", |cx| ended(cx, window));
    let rows = note_steps(cx, window, shown);
    assert_eq!(rows[2], "Copy the daemon: failed, Cancelled.");
    release();

    // A daemon that does not answer: the steps stop, the second question
    // says so, and its own confirm goes on.
    scripted.answer_machine_checks(vec![Ok(marked_check(DaemonFound::Found(this()), running))]);
    scripted.answer_running(vec![Err(RemoteError::NotAnswering { in_a_row: 1 })]);
    choose(cx, window, &third(), "Reinstall daemon…");
    question(cx, window, shown);
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the second question", |cx| {
        scripted.times(Asked::CheckMachine) == 7 && ended(cx, window) && dialog_open(cx, window)
    });
    note_steps(cx, window, shown);
    let text = question(cx, window, shown);
    assert!(text.contains("did not answer"), "the second question");
    click(cx, window, DAEMON_QUESTION_CONFIRM_ID);
    until(cx, "the steps after the second question", |cx| {
        scripted.times(Asked::CheckMachine) == 8 && ended(cx, window)
    });
    let rows = note_steps(cx, window, shown);
    assert_eq!(rows[3], "Start the daemon: done");
    assert!(!dialog_open(cx, window));
    // The link opened again after each run still does not get through.
    until(cx, "the scripted link's failure again", refused);
    assert!(!drawn(cx, window, DAEMON_QUESTION_CANCEL_ID));
}

#[gpui_kit::test]
fn a_whole_run_logs_nothing_the_machine_or_the_owner_said(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_thread_names(true)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    // The capture is proved before it is trusted: a line of this thread and
    // one of a thread spawned here are both in it.
    tracing::trace!("the capture's proof, from the test's own thread");
    std::thread::Builder::new()
        .name("capture-proof".into())
        .spawn(|| tracing::trace!("the capture's proof, from a spawned thread"))
        .unwrap()
        .join()
        .unwrap();
    let proof = captured.text();
    assert!(
        proof.contains("the capture's proof, from the test's own thread"),
        "the capture missed this thread"
    );
    assert!(
        proof.lines().any(|line| line.contains("capture-proof")
            && line.contains("the capture's proof, from a spawned thread")),
        "the capture missed a spawned thread"
    );

    // The fake remote machine, and the guard of its daemon's folder: made
    // after the machine, so dropped before its scratch folder goes.
    let fake = FakeRemote::without_daemon();
    let daemon_home = fake.remote_home().join("logged-folder");
    let _guard = StopsTheDaemon {
        home: daemon_home.clone(),
        control_dir: fake.ssh().control_dir().to_owned(),
    };
    // Its SSH configuration: reached through another machine. Only a
    // runtime with no address typed asks for it.
    fake.ssh()
        .answer_g("hostname logged-address.example\nproxyjump dev@logged-bastion.example\n");

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    // The bundles: this build's daemon for a machine of this computer's
    // kind (the fake remote is this computer), and a stand-in for the
    // scripted machine's kind.
    let bundles = BundleRoots {
        own: Some(OwnDaemon {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            folder: fake.bundle_of_this_daemon().folder,
        }),
        daemons_dir: home.join("daemons"),
    };
    let stand_in = bundles.daemons_dir.join("loggedos-loggedarch");
    fs::create_dir_all(stand_in.join("plugins")).unwrap();
    fs::write(stand_in.join("smithagentsd"), b"stub").unwrap();

    let scripted = ScriptedRemote::new(scripted_config(None, None));
    let link_remote = ScriptedRemote::new(scripted_config(None, None));
    link_remote.answer_checks(vec![
        Err(RemoteError::SshFailed {
            last_line: "ssh: connect to host logged-host.example port 22: Connection refused"
                .into(),
        }),
        Err(RemoteError::SshFailed {
            last_line: SSH_LINE.into(),
        }),
    ]);
    let port = free_port();
    // The second Workspace's runtime reaches the daemon the first part
    // installs, by another SSH port (which `fake-ssh` ignores): the list
    // holds one machine, SSH port and folder once.
    let list = json!({"version": 1, "last_opened": null,
        "workspaces": [
            {"id": "local", "name": "Local", "runtime": {"kind": "local"}},
            {"id": SECOND, "name": "logged workspace name two", "runtime": {
                "kind": "ssh", "name": "logged runtime name two",
                "destination": "dev@logged-host.example", "port": 2201,
                "home": "~/logged-folder", "data_path": "auto", "https_port": port,
                "https_listen": "127.0.0.1", "https_address": null}},
            {"id": THIRD, "name": "logged workspace name three", "runtime": {
                "kind": "ssh", "name": "logged runtime name three",
                "destination": "dev@logged-host.example", "port": SCRIPTED_PORT,
                "home": "~/logged-folder", "data_path": "port_forward", "https_port": 7443,
                "https_listen": "127.0.0.1", "https_address": null}}]});
    allow_link_threads(cx);
    let (remote, shells) = factories(
        &home,
        fake.ssh().program(),
        bundles,
        &scripted,
        &link_remote,
    );
    let (window, root) = open_with(cx, &home, list, remote, shells, false);
    press(cx, window, "cmd-shift-o");

    let shown = Shown::default();
    let mut secrets = vec![SCRIPTED_TOKEN.to_owned()];
    // Whatever the run's ending, the app quits before the guard stops the
    // daemon: its links and its runner end with it, so none starts the
    // daemon again.
    let run = catch_unwind(AssertUnwindSafe(|| {
        the_real_daemon(cx, window, &root, &daemon_home, &shown, &mut secrets);
        the_port_forward(cx, window, &root, &shown);
        the_scripted_machine(cx, window, &root, &scripted, &shown);
    }));
    cx.quit();
    drop(root);
    if let Err(panic) = run {
        resume_unwind(panic);
    }

    // The app home's lock, which is this computer's folder: a lock that
    // cannot be opened (the home is a file) and one another holder has are
    // logged by fixed words, without the path.
    let lock_dir = tempfile::tempdir().unwrap();
    let not_a_folder = lock_dir.path().join("logged-app-home");
    fs::write(&not_a_folder, "").unwrap();
    assert!(AppLock::take(&not_a_folder).unavailable());
    let held = lock_dir.path().join("logged-app-home-held");
    let first = AppLock::take(&held);
    assert!(AppLock::take(&held).list_read_only());
    drop(first);

    let log = captured.text();
    // The capture saw the runner's thread and the link's, and the lines
    // this task changed.
    for (thread, what) in [
        ("smithagents-remote", "the runner's"),
        ("smithagents-link", "the link's"),
    ] {
        assert!(
            log.lines().any(|line| line.contains(thread)),
            "the capture missed {what} thread"
        );
    }
    for line in [
        "ssh ended",
        "Compression=yes",
        "the relay uses HTTPS",
        "the relay uses the SSH port-forward",
        "running steps on a runtime's machine",
        "the steps failed",
        "the copy was cancelled",
        "reading the log of a runtime's daemon",
        "daemon link stopped",
        "daemon link failed",
        "the daemon on the other machine was not reached: ssh failed",
        "status message",
        "cannot open the app home's lock file",
        "another app process holds the app home's lock",
    ] {
        assert!(log.contains(line), "the capture missed {line:?}");
    }

    for word in [
        "logged workspace name",
        "logged runtime name",
        "logged-host",
        "logged-address",
        "logged-bastion",
        "logged-folder",
        "logged-user-home",
        "loggedos",
        "loggedarch",
        "loggedsh",
        "logged-tool",
        "logged daemon line",
        "logged-entry",
        "logged status text",
        "logged-app-home",
        "Permission denied",
    ] {
        assert!(!log.contains(word), "the log holds {word:?}");
    }
    assert!(
        !log.to_lowercase().contains("logged"),
        "the log holds a marked word"
    );
    assert_eq!(secrets.len(), 5, "two tokens and fingerprints, and a token");
    for (n, secret) in secrets.iter().enumerate() {
        assert!(!log.contains(secret.as_str()), "secret {n} is in the log");
    }
    // And no sentence the page showed is in it.
    let shown = shown.0.into_inner();
    assert!(shown.len() >= 40, "{} sentences were noted", shown.len());
    for (n, sentence) in shown.iter().enumerate() {
        assert!(
            !log.contains(sentence.as_str()),
            "sentence {n} the page showed is in the log"
        );
    }
}
