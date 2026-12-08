//! What a run on a runtime on another machine asks and says: the questions
//! a person answers before anything is changed there, the steps a run
//! shows, and what each ending says the run left (`install_vm`). Plain
//! tests over values the test builds: no window, no `ssh`, nothing reaches
//! another machine. The machine's check is
//! `smithagents_test_support::machine_check` (a Linux x86_64 machine that
//! is fine), changed where a test says so.

use std::fs::{self, File};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

use smithagents_app::check_vm::{
    check_warnings, git_missing_text, machine_text, no_agent_program_text, CHECK_LABEL,
    EDIT_ON_OPEN_TEXT, SSH_STEP, UPGRADE_HINT,
};
use smithagents_app::install_vm::{
    asked, cancel_copy_label, close_label, confirm_texts, connect_step_text, copy_progress_text,
    held_text, install_sign_in_note, step_failure_text, steps_title, steps_vm, try_again_label,
    ConnectState, QuestionContext, StepRowVm, StepState, StepsContext, StepsVm,
    ALREADY_INSTALLED_TEXT, CANCELLED_TEXT, CLOSE_LABEL, CONNECT_STEP, COPY_STEP,
    NOT_FOLLOWED_RUNTIME_TEXT, NOT_FOLLOWED_TEXT, REINSTALL_LABEL, RESTART_LABEL,
    RUNS_ELSEWHERE_TEXT, START_STEP, TRY_AGAIN_LABEL, UPGRADE_LABEL,
};
use smithagents_app::install_vm::{
    daemon_log_caption, daemon_log_title, log_no_answer_text, log_reading_text, show_log_label,
    LOG_LABEL, LOG_NOTE_TEXT,
};
use smithagents_app::workspace_vm::{remote_failure_text, size_text, CONNECTED_TEXT};
use smithagents_app::workspaces::{DataPathChoice, SshRuntime};
use smithagents_client::remote::{
    BundleRoots, DaemonFound, DaemonLog, Destination, ForwardReason, InstallEvent, InstallKind,
    MachineCheck, PathInUse, RemoteError, Step, StepNote, Tools, Unanswered,
};
use smithagents_core::daemon::{DaemonInfo, DaemonToken, DaemonVersion};
use smithagents_core::text;
use smithagents_test_support::machine_check;

use InstallEvent::{Done, Failed, Progress, Running};
use InstallKind::{Install, Reinstall, Restart, Upgrade};
use Step::{Check, Copy, Ssh, Start};

/// The runtime's shown name in every text; its Workspace is "Studio".
const NAME: &str = "build box";

const NOTHING_CHANGED: &str = "Nothing was changed on build box.";
const COPY_LEFT: &str = "Nothing was stopped or replaced on build box. A part of the copy may be \
                         left in the daemon's folder there; the next copy tries to remove it \
                         first.";
const NOT_KNOWN: &str = "What runs on build box now is not known. Check the machine, on this \
                         runtime's row, says what is there.";

/// dev@build.example's defaults: ~/.smithagents, HTTPS on port 7443 at
/// 0.0.0.0.
fn ssh() -> SshRuntime {
    SshRuntime::new(Destination::parse("dev@build.example").unwrap())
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

/// The lockfile of the daemon running there.
fn info() -> DaemonInfo {
    DaemonInfo {
        pid: 6161,
        port: 50123,
        token: DaemonToken::new("made-up-token"),
        version: this().version,
        tls: None,
    }
}

/// A folder of this computer's bundles holding `linux-x86_64` of 48 MB. The
/// folder goes when the value does.
struct Bundles {
    _scratch: tempfile::TempDir,
    roots: BundleRoots,
}

fn bundles() -> Bundles {
    let scratch = tempfile::tempdir().unwrap();
    let daemons_dir = scratch.path().join("daemons");
    let folder = daemons_dir.join("linux-x86_64");
    fs::create_dir_all(folder.join("plugins")).unwrap();
    File::create(folder.join("smithagentsd"))
        .unwrap()
        .set_len(48_000_000)
        .unwrap();
    Bundles {
        roots: BundleRoots {
            own: None,
            daemons_dir,
        },
        _scratch: scratch,
    }
}

/// What the steps' texts need, `open` whether the runtime is the open
/// Workspace's.
fn context(open: bool, bundles: &Bundles) -> StepsContext {
    StepsContext {
        name: NAME.to_owned(),
        ssh: ssh(),
        open,
        bundles: bundles.roots.clone(),
        expected: this(),
    }
}

/// `error`'s sentence, the app's.
fn said(error: &RemoteError) -> String {
    remote_failure_text(NAME, "dev@build.example", error)
}

/// `kind`'s steps (no "Connect") after `events`, each told at `t`.
fn told(kind: InstallKind, context: &StepsContext, events: &[InstallEvent], t: Instant) -> StepsVm {
    let mut vm = steps_vm(kind, NAME, false);
    for event in events {
        vm.apply(context, event, t);
    }
    vm
}

/// The events of a run up to the check, done with `check`.
fn checked(check: MachineCheck) -> Vec<InstallEvent> {
    vec![
        Running(Ssh),
        Done(Ssh, StepNote::None),
        Running(Check),
        Done(Check, StepNote::Machine(Box::new(check))),
    ]
}

/// The state of the row labelled `label`.
fn row<'a>(vm: &'a StepsVm, label: &str) -> &'a StepState {
    &vm.rows
        .iter()
        .find(|row| row.label == label)
        .unwrap_or_else(|| panic!("no row {label}"))
        .state
}

fn failed(text: &str) -> StepState {
    StepState::Failed(text.to_owned())
}

#[test]
fn the_steps_say_what_they_did() {
    let with = bundles();
    let context = context(false, &with);
    let t = Instant::now();
    let check = machine_check(DaemonFound::Missing, None);
    let mut vm = steps_vm(Install, NAME, true);
    assert_eq!(vm.title, "Installing on build box");
    assert_eq!(
        vm.rows.iter().map(|r| r.label).collect::<Vec<_>>(),
        [
            "Connect over SSH",
            "Check the machine",
            "Copy the daemon",
            "Start the daemon",
            "Connect"
        ]
    );
    assert!(vm.rows.iter().all(|row| row.state == StepState::Pending));
    assert_eq!(vm.row_label(0, t), "Connect over SSH: pending");

    // Running, with the time passed alone; then done with no text.
    vm.apply(&context, &Running(Ssh), t);
    assert_eq!(vm.row_text(0, t + Duration::from_secs(12)), "12 s");
    assert_eq!(
        vm.row_label(0, t + Duration::from_secs(65)),
        "Connect over SSH: running, 1 min 5 s"
    );
    vm.apply(&context, &Done(Ssh, StepNote::None), t);
    assert_eq!(vm.rows[0].state, StepState::Done(None));
    assert_eq!(vm.row_label(0, t), "Connect over SSH: done");

    vm.apply(&context, &Running(Check), t);
    vm.apply(
        &context,
        &Done(Check, StepNote::Machine(Box::new(check.clone()))),
        t,
    );
    assert_eq!(
        vm.rows[1].state,
        StepState::Done(Some(
            "Linux x86_64 · git 2.43.0 · Claude Code 2.1.332".into()
        ))
    );
    assert_eq!(
        vm.rows[1].state,
        StepState::Done(Some(machine_text(&check)))
    );
    assert!(vm.warnings.is_empty(), "{:?}", vm.warnings);

    vm.apply(&context, &Running(Copy), t);
    assert!(vm.cancel);
    vm.apply(
        &context,
        &Progress {
            done: 31_000_000,
            total: 48_000_000,
        },
        t,
    );
    assert_eq!(
        vm.row_text(2, t + Duration::from_secs(12)),
        "31 of 48 MB · 12 s"
    );
    assert_eq!(
        vm.row_label(2, t + Duration::from_secs(12)),
        "Copy the daemon: running, 31 of 48 MB · 12 s"
    );
    vm.apply(
        &context,
        &Done(Copy, StepNote::Copied { bytes: 48_000_000 }),
        t,
    );
    assert!(!vm.cancel);
    assert_eq!(vm.rows[2].state, StepState::Done(Some("48 MB".into())));
    assert_eq!(
        vm.rows[2].state,
        StepState::Done(Some(size_text(48_000_000)))
    );
    vm.apply(&context, &Running(Start), t);
    vm.apply(&context, &Done(Start, StepNote::Started(info())), t);
    assert_eq!(vm.row_label(3, t), "Start the daemon: done");
    vm.end(&context, Install, &Ok(info()), false);
    assert!(vm.ended && !vm.try_again && !vm.cancel);
    assert_eq!(vm.ending, None);

    // "Connect": waiting, its time from the first wait; then how it
    // connected.
    vm.connect(ConnectState::Waiting(None), t);
    vm.connect(
        ConnectState::Waiting(Some(
            "SSH to dev@build.example did not answer in time.".into(),
        )),
        t + Duration::from_secs(5),
    );
    assert_eq!(
        vm.rows[4].state,
        StepState::Running {
            text: Some("SSH to dev@build.example did not answer in time.".into()),
            since: t
        }
    );
    assert_eq!(
        vm.row_label(4, t + Duration::from_secs(7)),
        "Connect: running, SSH to dev@build.example did not answer in time. · 7 s"
    );
    vm.connect(
        ConnectState::Connected(Some(PathInUse::PortForward(ForwardReason::Unreachable {
            host: "build.example".into(),
            port: 7443,
        }))),
        t,
    );
    assert_eq!(
        vm.rows[4].state,
        StepState::Done(Some(
            "SSH port-forward: port 7443 cannot be reached from this computer".into()
        ))
    );
    vm.connect(ConnectState::Stopped("The daemon did not start.".into()), t);
    assert_eq!(vm.rows[4].state, failed("The daemon did not start."));
    assert_eq!(
        vm.row_label(4, t),
        "Connect: failed, The daemon did not start."
    );
    vm.connect(ConnectState::Left, t);
    assert_eq!(
        vm.rows[4].state,
        StepState::Done(Some(NOT_FOLLOWED_TEXT.into()))
    );
    assert_eq!(
        NOT_FOLLOWED_TEXT,
        "Not followed: another Workspace was opened."
    );
    vm.connect(ConnectState::LeftForRuntime, t);
    assert_eq!(
        vm.rows[4].state,
        StepState::Done(Some(NOT_FOLLOWED_RUNTIME_TEXT.into()))
    );
    assert_eq!(
        NOT_FOLLOWED_RUNTIME_TEXT,
        "Not followed: another runtime of this Workspace was shown."
    );

    // A run without "Connect" has no row for it, and keeps its rows.
    let mut restart = steps_vm(Restart, NAME, false);
    assert_eq!(restart.rows.len(), 3);
    assert_eq!(
        restart.rows.iter().map(|r| r.label).collect::<Vec<_>>(),
        ["Connect over SSH", "Check the machine", "Start the daemon"]
    );
    let before = restart.clone();
    restart.connect(ConnectState::Connected(None), t);
    assert_eq!(restart, before);

    // This app's daemon was there already.
    let mut upgrade = steps_vm(Upgrade, NAME, false);
    upgrade.apply(&context, &Running(Copy), t);
    upgrade.apply(&context, &Done(Copy, StepNote::AlreadyInstalled), t);
    assert_eq!(
        upgrade.rows[2].state,
        StepState::Done(Some("Already installed".into()))
    );
    assert_eq!(ALREADY_INSTALLED_TEXT, "Already installed");

    for (kind, title) in [
        (Install, "Installing on build box"),
        (Upgrade, "Upgrading the daemon on build box"),
        (Reinstall, "Reinstalling the daemon on build box"),
        (Restart, "Restarting the daemon on build box"),
    ] {
        assert_eq!(steps_title(kind, NAME), title);
        assert_eq!(steps_vm(kind, NAME, false).title, title);
    }
}

#[test]
fn the_connect_row_says_the_path_taken() {
    assert_eq!(connect_step_text(None), "Connected");
    assert_eq!(connect_step_text(None), CONNECTED_TEXT);
    assert_eq!(
        connect_step_text(Some(&PathInUse::Https {
            host: "build.example".into(),
            port: 7443
        })),
        "HTTPS, port 7443"
    );
    assert_eq!(
        connect_step_text(Some(&PathInUse::PortForward(ForwardReason::Unreachable {
            host: "build.example".into(),
            port: 7443
        }))),
        "SSH port-forward: port 7443 cannot be reached from this computer"
    );
    // Any other reason: the runtime's popover says it.
    for reason in [
        ForwardReason::Always {
            still_listens: Some(7443),
        },
        ForwardReason::NoHttps,
        ForwardReason::Proxied {
            host: "build.example".into(),
        },
        ForwardReason::Impostor {
            host: "build.example".into(),
            port: 7443,
        },
    ] {
        assert_eq!(
            connect_step_text(Some(&PathInUse::PortForward(reason))),
            "SSH port-forward"
        );
    }
}

#[test]
fn the_copys_progress_never_reads_above_its_total() {
    assert_eq!(copy_progress_text(31_000_000, 48_000_000), "31 of 48 MB");
    assert_eq!(copy_progress_text(0, 48_000_000), "0 of 48 MB");
    // Rounded down, and never above the total.
    assert_eq!(copy_progress_text(47_999_999, 48_000_000), "47 of 48 MB");
    assert_eq!(copy_progress_text(48_000_000, 48_000_000), "48 of 48 MB");
    assert_eq!(copy_progress_text(60_000_000, 48_000_000), "48 of 48 MB");
    // The total as size_text says it, the part in its unit.
    assert_eq!(
        copy_progress_text(1_200_000_000, 2_000_000_000),
        format!("1 of {}", size_text(2_000_000_000))
    );
}

/// What every start does, said by every question: with HTTPS (the
/// defaults, every address).
const LISTENS: &str = " The daemon listens on port 7443 on every address there and keeps running \
                       after this app quits.";
/// With the SSH port-forward only.
const KEEPS_RUNNING: &str = " The daemon keeps running after this app quits.";
/// A Reinstall's text where the last check found no daemon there: it
/// always copies, so it replaces any program file there.
const REINSTALL_NOTHING_RUNS: &str = "SmithAgents puts its daemon in ~/.smithagents on \
                                      dev@build.example, in place of any that is there, and \
                                      starts it there.";

#[test]
fn the_questions_read_as_the_designs_and_the_rulings_say() {
    let ssh = ssh();
    let none = QuestionContext::default();
    assert_eq!(
        confirm_texts(InstallKind::Upgrade, "build box", &ssh, &none),
        (
            "Upgrade the daemon on build box?".into(),
            "The daemon there stops while it is replaced. Agents working on build box are cut off \
             mid-turn and show as dead until they get their next message. The daemon listens on \
             port 7443 on every address there and keeps running after this app quits."
                .into(),
            "Upgrade"
        )
    );
    assert_eq!(
        confirm_texts(InstallKind::Install, "build box", &ssh, &none),
        (
            "Install the daemon on build box?".into(),
            "SmithAgents puts its daemon in ~/.smithagents on dev@build.example, unless this \
             app's is there already, and starts it there. The daemon listens on port 7443 on \
             every address there and keeps running after this app quits."
                .into(),
            "Install"
        )
    );
    assert_eq!(
        confirm_texts(InstallKind::Reinstall, "build box", &ssh, &none),
        (
            "Reinstall the daemon on build box?".into(),
            "The daemon there stops while it is replaced. Agents working on build box are cut off \
             mid-turn and show as dead until they get their next message. The daemon listens on \
             port 7443 on every address there and keeps running after this app quits."
                .into(),
            "Reinstall"
        )
    );
    assert_eq!(
        confirm_texts(InstallKind::Restart, "build box", &ssh, &none),
        (
            "Restart the daemon on build box?".into(),
            "The daemon there stops and starts again. Agents working on build box are cut off \
             mid-turn and show as dead until they get their next message. The daemon listens on \
             port 7443 on every address there and keeps running after this app quits."
                .into(),
            "Restart"
        )
    );

    // The port-forward: every question says the daemon keeps running, and
    // names no port.
    let mut forward = ssh.clone();
    forward.data_path = DataPathChoice::PortForward;
    assert_eq!(
        confirm_texts(InstallKind::Install, "build box", &forward, &none).1,
        "SmithAgents puts its daemon in ~/.smithagents on dev@build.example, unless this app's is \
         there already, and starts it there. The daemon keeps running after this app quits."
    );
    assert_eq!(
        confirm_texts(InstallKind::Restart, "build box", &forward, &none).1,
        "The daemon there stops and starts again. Agents working on build box are cut off \
         mid-turn and show as dead until they get their next message. The daemon keeps running \
         after this app quits."
    );
    // Another listen address names it, for every kind; :: is every address
    // too; the folder is the one typed.
    let mut at = ssh.clone();
    at.https_listen = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10));
    at.https_port = 9443;
    assert_eq!(
        confirm_texts(InstallKind::Install, "build box", &at, &none).1,
        "SmithAgents puts its daemon in ~/.smithagents on dev@build.example, unless this app's is \
         there already, and starts it there. The daemon listens on port 9443 at 192.0.2.10 there \
         and keeps running after this app quits."
    );
    assert!(confirm_texts(InstallKind::Upgrade, "build box", &at, &none)
        .1
        .ends_with(
            " The daemon listens on port 9443 at 192.0.2.10 there and keeps running after this \
             app quits."
        ));
    let mut every = ssh.clone();
    every.https_listen = IpAddr::V6(Ipv6Addr::UNSPECIFIED);
    every.home = smithagents_client::remote::RemoteHome::parse("/path/to/daemon").unwrap();
    assert_eq!(
        confirm_texts(InstallKind::Install, "build box", &every, &none).1,
        "SmithAgents puts its daemon in /path/to/daemon on dev@build.example, unless this app's \
         is there already, and starts it there. The daemon listens on port 7443 on every address \
         there and keeps running after this app quits."
    );

    // S5: where the last check of that place found no daemon, Upgrade's and
    // Reinstall's titles and buttons, and the text that says nothing stops:
    // Install's for an Upgrade; for a Reinstall, which always copies, that
    // its daemon is put there in place of any. Restart's is its own.
    let none_there = QuestionContext {
        none_there: true,
        ..none.clone()
    };
    for (connection, start) in [(&ssh, LISTENS), (&forward, KEEPS_RUNNING)] {
        let install_text = confirm_texts(InstallKind::Install, "build box", connection, &none).1;
        assert_eq!(
            confirm_texts(InstallKind::Upgrade, "build box", connection, &none_there),
            (
                "Upgrade the daemon on build box?".into(),
                install_text,
                "Upgrade"
            )
        );
        assert_eq!(
            confirm_texts(InstallKind::Reinstall, "build box", connection, &none_there),
            (
                "Reinstall the daemon on build box?".into(),
                format!("{REINSTALL_NOTHING_RUNS}{start}"),
                "Reinstall"
            )
        );
        assert_eq!(
            confirm_texts(InstallKind::Restart, "build box", connection, &none_there),
            confirm_texts(InstallKind::Restart, "build box", connection, &none)
        );
    }
    let mut folder = ssh.clone();
    folder.home = smithagents_client::remote::RemoteHome::parse("/path/to/daemon").unwrap();
    assert_eq!(
        confirm_texts(InstallKind::Reinstall, "build box", &folder, &none_there).1,
        "SmithAgents puts its daemon in /path/to/daemon on dev@build.example, in place of any that \
         is there, and starts it there. The daemon listens on port 7443 on every address there \
         and keeps running after this app quits."
    );

    // B3: the second question.
    let silent = QuestionContext {
        unanswered: true,
        ..none.clone()
    };
    assert_eq!(
        confirm_texts(InstallKind::Reinstall, "build box", &ssh, &silent).1,
        "The daemon on build box did not answer, so its version is not known. The daemon there \
         stops while it is replaced. Agents working on build box are cut off mid-turn and show as \
         dead until they get their next message. The daemon listens on port 7443 on every address \
         there and keeps running after this app quits."
    );
    assert!(
        confirm_texts(InstallKind::Reinstall, "build box", &ssh, &silent)
            .1
            .starts_with(&said(&RemoteError::DidNotAnswer))
    );

    // After a run that found a daemon running where the question said none
    // ran: it says so first, and that the daemon stops, whatever the record.
    let runs_now = QuestionContext {
        runs_now: true,
        none_there: true,
        ..none.clone()
    };
    assert_eq!(
        confirm_texts(InstallKind::Upgrade, "build box", &ssh, &runs_now),
        (
            "Upgrade the daemon on build box?".into(),
            "A SmithAgents daemon is running on build box now. The daemon there stops while it is \
             replaced. Agents working on build box are cut off mid-turn and show as dead until \
             they get their next message. The daemon listens on port 7443 on every address there \
             and keeps running after this app quits."
                .into(),
            "Upgrade"
        )
    );
    assert!(
        confirm_texts(InstallKind::Reinstall, "build box", &ssh, &runs_now)
            .1
            .starts_with(&format!("{} ", said(&RemoteError::RunsThere)))
    );

    // W9: the run holds the open Workspace's link.
    let held = QuestionContext {
        holds_open: Some("Studio".into()),
        ..none
    };
    assert!(confirm_texts(InstallKind::Restart, "build box", &ssh, &held)
        .1
        .ends_with(
            " The daemon listens on port 7443 on every address there and keeps running after this \
             app quits. This window's chat tabs of Studio close, and this app connects to the \
             daemon there again when the steps end."
        ));
}

/// Every question, for every context a caller can build and both
/// connections, names what the run can change and where: the daemon put
/// there and started, or the daemon there stopped and the agents working
/// there cut off; what every start does; that a daemon runs now, or did
/// not answer; what happens to this window. Where `none_there` contradicts
/// `unanswered` or `runs_now`, the question says the stronger thing: a
/// daemon runs there, and it stops.
#[test]
fn no_question_says_less_than_the_run_can_do() {
    let mut forward = ssh();
    forward.data_path = DataPathChoice::PortForward;
    let install =
        "SmithAgents puts its daemon in ~/.smithagents on dev@build.example, unless this \
                   app's is there already, and starts it there.";
    let replaced = "The daemon there stops while it is replaced. Agents working on build box are \
                    cut off mid-turn and show as dead until they get their next message.";
    let restarted = "The daemon there stops and starts again. Agents working on build box are cut \
                     off mid-turn and show as dead until they get their next message.";
    let running = format!("{} ", said(&RemoteError::RunsThere));
    let silent = format!("{} ", said(&RemoteError::DidNotAnswer));
    let window = " This window's chat tabs of Studio close, and this app connects to the daemon \
                  there again when the steps end.";
    for (connection, start) in [(ssh(), LISTENS), (forward, KEEPS_RUNNING)] {
        for (kind, title, button) in [
            (Install, "Install the daemon on build box?", "Install"),
            (Upgrade, "Upgrade the daemon on build box?", "Upgrade"),
            (Reinstall, "Reinstall the daemon on build box?", "Reinstall"),
            (Restart, "Restart the daemon on build box?", "Restart"),
        ] {
            for runs_now in [false, true] {
                for unanswered in [false, true] {
                    for holds_open in [None, Some("Studio".to_owned())] {
                        for none_there in [false, true] {
                            let what = format!(
                                "{start} {kind:?} {runs_now} {unanswered} {holds_open:?} \
                                 {none_there}"
                            );
                            let context = QuestionContext {
                                unanswered,
                                runs_now,
                                holds_open: holds_open.clone(),
                                none_there,
                            };
                            let (said_title, text, said_button) =
                                confirm_texts(kind, NAME, &connection, &context);
                            assert_eq!(said_title, title, "{what}");
                            assert_eq!(said_button, button, "{what}");

                            let mut rest = text.as_str();
                            if runs_now {
                                rest = rest
                                    .strip_prefix(running.as_str())
                                    .unwrap_or_else(|| panic!("{what}: {text}"));
                            } else {
                                assert!(!text.contains("is running on"), "{what}: {text}");
                            }
                            if unanswered {
                                rest = rest
                                    .strip_prefix(silent.as_str())
                                    .unwrap_or_else(|| panic!("{what}: {text}"));
                            } else {
                                assert!(!text.contains("did not answer"), "{what}: {text}");
                            }
                            if holds_open.is_some() {
                                rest = rest
                                    .strip_suffix(window)
                                    .unwrap_or_else(|| panic!("{what}: {text}"));
                            } else {
                                assert!(!text.contains("chat tabs"), "{what}: {text}");
                            }
                            // Every start: where it listens, and that it
                            // keeps running.
                            rest = rest
                                .strip_suffix(start)
                                .unwrap_or_else(|| panic!("{what}: {text}"));
                            // Nothing runs there only where the last check
                            // found none and nothing since said that one
                            // runs.
                            let stops = match kind {
                                Install => false,
                                Upgrade | Reinstall => !none_there || unanswered || runs_now,
                                Restart => true,
                            };
                            let expected = match kind {
                                Restart => restarted,
                                _ if stops => replaced,
                                Reinstall => REINSTALL_NOTHING_RUNS,
                                _ => install,
                            };
                            assert_eq!(rest, expected, "{what}");
                            if stops {
                                assert!(rest.contains("The daemon there stops"), "{what}");
                                assert!(
                                    rest.contains(
                                        "Agents working on build box are cut off mid-turn"
                                    ),
                                    "{what}"
                                );
                            } else {
                                assert!(
                                    rest.contains(
                                        "puts its daemon in ~/.smithagents on dev@build.example"
                                    ),
                                    "{what}"
                                );
                                assert!(rest.contains("and starts it there"), "{what}");
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_failed_step_says_why_and_what_the_run_left() {
    let with = bundles();
    let closed = context(false, &with);
    let open = context(true, &with);
    let t = Instant::now();
    // A run of `kind` that fails at the copy with `error`, ended.
    let at_the_copy = |context: &StepsContext, kind: InstallKind, error: RemoteError| {
        let mut events = checked(machine_check(DaemonFound::Missing, None));
        events.extend([Running(Copy), Failed(Copy, error.clone())]);
        let mut vm = told(kind, context, &events, t);
        vm.end(context, kind, &Err((Copy, error)), false);
        vm
    };

    let vm = at_the_copy(&closed, Install, RemoteError::NoTar);
    assert_eq!(
        vm.rows[2].state,
        failed("tar is not installed on build box. SmithAgents needs it to copy the daemon.")
    );
    assert_eq!(vm.ending.as_deref(), Some(NOTHING_CHANGED));
    assert!(vm.try_again && vm.ended && !vm.cancel);

    // Every stop before the copy: nothing was changed.
    for error in [
        RemoteError::NotWritable,
        RemoteError::ForeignBin,
        RemoteError::StrayInBin {
            names: vec![".DS_Store".into()],
            count: 1,
        },
        RemoteError::NoBundle {
            os: "linux".into(),
            arch: "riscv64".into(),
            folder: Some(with.roots.daemons_dir.join("linux-riscv64")),
        },
        RemoteError::BadBundle {
            path: with.roots.daemons_dir.join("linux-x86_64"),
            reason: "smithagentsd: could not be read".into(),
        },
        RemoteError::NoRoom {
            free: 50_000_000,
            needed: 148_000_000,
        },
        RemoteError::CannotTellMounts,
    ] {
        for kind in [Install, Upgrade, Reinstall] {
            let vm = at_the_copy(&closed, kind, error.clone());
            assert_eq!(vm.rows[2].state, failed(&said(&error)), "{kind:?}");
            assert_eq!(vm.ending.as_deref(), Some(NOTHING_CHANGED), "{kind:?}");
            assert!(vm.try_again, "{kind:?}");
        }
    }

    // The copy's own refusal, word for word: a part may be left there.
    let refused = RemoteError::CopyFailed {
        last_line: "the folder bin there is not a SmithAgents daemon's, and was left as it is"
            .into(),
    };
    let vm = at_the_copy(&closed, Upgrade, refused);
    assert_eq!(
        vm.rows[2].state,
        failed(
            "Copying the daemon to build box failed: the folder bin there is not a SmithAgents \
             daemon's, and was left as it is"
        )
    );
    assert_eq!(vm.ending.as_deref(), Some(COPY_LEFT));
    assert!(vm.try_again);
    let wrong = RemoteError::WrongBundle {
        folder: "/path/to/home/.smithagents/bin.new".into(),
        got: None,
        needed: this(),
    };
    assert_eq!(
        at_the_copy(&closed, Reinstall, wrong).ending.as_deref(),
        Some(COPY_LEFT)
    );

    // At "Connect over SSH" or "Check the machine": nothing was changed.
    // Every refusal of the check, the question's own failures among them.
    let at_the_check = |context: &StepsContext, kind: InstallKind, error: RemoteError| {
        let events = [
            Running(Ssh),
            Done(Ssh, StepNote::None),
            Running(Check),
            Failed(Check, error.clone()),
        ];
        let mut vm = told(kind, context, &events, t);
        vm.end(context, kind, &Err((Check, error)), false);
        vm
    };
    for error in [
        RemoteError::RunsWithoutProgram,
        RemoteError::Newer {
            running: newer(),
            needed: this(),
        },
        RemoteError::NotInstalled,
        RemoteError::Unusable,
        RemoteError::NoCheck,
        RemoteError::CannotTellMounts,
        RemoteError::NoLocalRelay,
        RemoteError::SshMissing,
        RemoteError::SshFailed {
            last_line: "Connection refused".into(),
        },
        RemoteError::SshTimedOut,
        RemoteError::ForwardFailed {
            last_line: "Host key verification failed.".into(),
        },
        RemoteError::BadAnswer("the health answer could not be read".into()),
        RemoteError::DidNotAnswer,
        RemoteError::RunsThere,
    ] {
        for kind in [Install, Upgrade, Reinstall, Restart] {
            let vm = at_the_check(&closed, kind, error.clone());
            assert_eq!(vm.rows[1].state, failed(&said(&error)), "{error:?}");
            assert_eq!(vm.ending.as_deref(), Some(NOTHING_CHANGED), "{error:?}");
            // The root asks its question again after these two.
            assert_eq!(
                vm.try_again,
                !matches!(error, RemoteError::DidNotAnswer | RemoteError::RunsThere),
                "{error:?}"
            );
            assert!(vm.ended, "{error:?}");
        }
    }
    let vm = at_the_check(&closed, Reinstall, RemoteError::DidNotAnswer);
    assert_eq!(
        vm.row_label(1, t),
        "Check the machine: failed, The daemon on build box did not answer, so its version is not \
         known."
    );
    let vm = at_the_check(&closed, Upgrade, RemoteError::RunsThere);
    assert_eq!(
        vm.row_label(1, t),
        "Check the machine: failed, A SmithAgents daemon is running on build box now."
    );
    assert_eq!(
        vm.ending.as_deref(),
        Some("Nothing was changed on build box.")
    );
    assert!(!vm.try_again);
    let ssh_failed = RemoteError::SshFailed {
        last_line: "Connection refused".into(),
    };
    let mut vm = told(
        Restart,
        &closed,
        &[Running(Ssh), Failed(Ssh, ssh_failed.clone())],
        t,
    );
    vm.end(&closed, Restart, &Err((Ssh, ssh_failed)), false);
    assert_eq!(
        vm.row_label(0, t),
        "Connect over SSH: failed, SSH to dev@build.example failed: Connection refused"
    );
    assert_eq!(vm.ending.as_deref(), Some(NOTHING_CHANGED));
    assert!(vm.try_again);

    // An older daemon points at Upgrade… on its row.
    let older_one = RemoteError::Older {
        running: older(),
        needed: this(),
    };
    let vm = at_the_check(&closed, Install, older_one.clone());
    assert_eq!(
        vm.rows[1].state,
        failed(&format!(
            "{} Upgrade… on this runtime's row replaces it, after asking.",
            said(&older_one)
        ))
    );
    assert_eq!(
        step_failure_text(&closed, &older_one),
        format!("{}{UPGRADE_HINT}", said(&older_one))
    );

    // On the open Workspace's runtime, what says to change the SSH fields
    // gains how; nothing else does.
    let vm = at_the_copy(&open, Upgrade, RemoteError::ForeignBin);
    assert_eq!(
        vm.rows[2].state,
        failed(&format!(
            "{} To change its SSH fields, show another runtime of this Workspace first, or \
             open another Workspace.",
            said(&RemoteError::ForeignBin)
        ))
    );
    for error in [
        RemoteError::ForeignBin,
        RemoteError::NotWritable,
        RemoteError::PortInUse { port: 7443 },
        RemoteError::CannotTellMounts,
    ] {
        assert_eq!(
            step_failure_text(&open, &error),
            format!("{}{EDIT_ON_OPEN_TEXT}", said(&error)),
            "{error:?}"
        );
        assert_eq!(
            step_failure_text(&closed, &error),
            said(&error),
            "{error:?}"
        );
    }
    let stray = RemoteError::StrayInBin {
        names: vec![".DS_Store".into()],
        count: 1,
    };
    assert_eq!(step_failure_text(&open, &stray), said(&stray));
    assert_eq!(
        said(&stray),
        "The daemon's bin folder on build box also holds \".DS_Store\", which is not SmithAgents' \
         own. Remove it there, then try again."
    );
    // A start that could not listen: the clause follows its sentence,
    // before the daemon's line.
    let could_not_listen = RemoteError::DidNotStart {
        exit: Some(4),
        log: vec!["smithagentsd: could not listen on 0.0.0.0:7443: Address already in use".into()],
    };
    assert_eq!(
        step_failure_text(&open, &could_not_listen),
        "The daemon on build box could not listen on port 7443. Choose another HTTPS port for \
         this runtime. To change its SSH fields, show another runtime of this Workspace first, \
         or open another Workspace.\nsmithagentsd: \
         could not listen on 0.0.0.0:7443: Address already in use"
    );
    assert_eq!(
        step_failure_text(&closed, &could_not_listen),
        said(&could_not_listen)
    );
    for did_not_start in [
        RemoteError::DidNotStart {
            exit: Some(1),
            log: vec!["boom".into()],
        },
        RemoteError::DidNotStart {
            exit: None,
            log: Vec::new(),
        },
    ] {
        assert_eq!(
            step_failure_text(&open, &did_not_start),
            said(&did_not_start)
        );
    }

    // What the other machine said is shown on one line, clean.
    let dirty = RemoteError::SshFailed {
        last_line: "Permission\u{202e} denied\r(publickey).\u{2028}".into(),
    };
    let text = step_failure_text(&closed, &dirty);
    assert!(!text.chars().any(text::hidden), "{text:?}");
    assert!(!text.contains('\n') && !text.contains('\r'), "{text:?}");
    assert!(
        text.contains("SSH to dev@build.example failed: Permission denied (publickey)."),
        "{text}"
    );
    for dirty in [
        RemoteError::ForwardFailed {
            last_line: "a\u{202e}b\r\nc".into(),
        },
        RemoteError::CopyFailed {
            last_line: "a\u{202e}b\r\nc".into(),
        },
    ] {
        let text = step_failure_text(&closed, &dirty);
        assert!(!text.chars().any(text::hidden), "{text:?}");
        assert!(text.ends_with("a b c"), "{text:?}");
    }
}

/// How the check found the daemon there running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ran {
    /// Nothing ran there.
    No,
    /// A daemon ran there, and answered what it is.
    Answered,
    /// A daemon ran there and did not answer, and the run went on.
    Silent,
}

#[test]
fn a_failed_start_says_what_the_run_left() {
    let with = bundles();
    let context = context(false, &with);
    let t = Instant::now();
    // A run of `kind` whose check found `daemon` and a daemon running as
    // `ran` says, its copy done with `copy` (none for a restart), whose
    // start fails with `error`, ended.
    let at_the_start = |kind: InstallKind,
                        daemon: DaemonFound,
                        ran: Ran,
                        copy: Option<StepNote>,
                        error: RemoteError| {
        let running = (ran != Ran::No).then(info);
        let mut events = checked(machine_check(daemon, running));
        if ran == Ran::Silent {
            events.insert(3, InstallEvent::Unanswered);
        }
        if let Some(note) = copy {
            events.extend([Running(Copy), Done(Copy, note)]);
        }
        events.extend([Running(Start), Failed(Start, error.clone())]);
        let mut vm = told(kind, &context, &events, t);
        vm.end(&context, kind, &Err((Start, error)), false);
        assert!(vm.ended && vm.try_again && !vm.cancel);
        vm
    };
    let copied = || Some(StepNote::Copied { bytes: 48_000_000 });
    let nothing_copied = || Some(StepNote::AlreadyInstalled);
    let did_not_start = || RemoteError::DidNotStart {
        exit: Some(1),
        log: vec!["boom".into()],
    };
    const STOPPED: &str = "The daemon on build box was stopped and did not start again.";

    // The daemon there did not stop: nothing was replaced, and it says how
    // to stop it by hand.
    let vm = at_the_start(
        Upgrade,
        DaemonFound::Found(older()),
        Ran::Answered,
        copied(),
        RemoteError::DidNotStop,
    );
    assert_eq!(
        *row(&vm, START_STEP),
        failed(
            "The daemon on build box did not stop. To stop it by hand on that machine, see \
             \"Switching and quitting\" in the Workspaces guide."
        )
    );
    assert_eq!(
        *row(&vm, START_STEP),
        failed(&format!(
            "{} To stop it by hand on that machine, see \"Switching and quitting\" in the \
             Workspaces guide.",
            said(&RemoteError::DidNotStop)
        ))
    );
    assert_eq!(
        vm.ending.as_deref(),
        Some("Nothing was replaced on build box: the daemon there did not stop, and still runs.")
    );
    let vm = at_the_start(
        Restart,
        DaemonFound::Found(this()),
        Ran::Answered,
        None,
        RemoteError::DidNotStop,
    );
    assert_eq!(
        vm.ending.as_deref(),
        Some("Nothing was replaced on build box: the daemon there did not stop, and still runs.")
    );

    // The new daemon could not be put in place. A daemon that ran there may
    // have been stopped (an activation that refuses a folder does so before
    // its stop), and whether it runs now is not known; where none ran, what
    // runs there now is not known.
    let not_in_place = RemoteError::CopyFailed {
        last_line: "the new daemon could not be put in place".into(),
    };
    let refused_before_its_stop = RemoteError::CopyFailed {
        last_line: "the folder bin there is not a SmithAgents daemon's, and was left as it is"
            .into(),
    };
    for (kind, daemon, ran) in [
        (Upgrade, DaemonFound::Found(older()), Ran::Answered),
        (Reinstall, DaemonFound::Found(this()), Ran::Answered),
        (Reinstall, DaemonFound::Unusable, Ran::Silent),
        (Upgrade, DaemonFound::Missing, Ran::Silent),
    ] {
        for error in [not_in_place.clone(), refused_before_its_stop.clone()] {
            let vm = at_the_start(kind, daemon.clone(), ran, copied(), error.clone());
            assert_eq!(
                vm.ending.as_deref(),
                Some(
                    "The new daemon could not be put in place on build box. The daemon that ran \
                     there may have been stopped, and whether it runs now is not known. Check the \
                     machine, on this runtime's row, says what is there."
                ),
                "{kind:?} {ran:?} {error:?}"
            );
            assert_eq!(*row(&vm, START_STEP), failed(&said(&error)));
        }
    }
    for (kind, daemon) in [
        (Install, DaemonFound::Missing),
        (Upgrade, DaemonFound::Missing),
        (Upgrade, DaemonFound::Found(older())),
        (Reinstall, DaemonFound::Found(this())),
        (Reinstall, DaemonFound::Unusable),
    ] {
        let vm = at_the_start(kind, daemon, Ran::No, copied(), not_in_place.clone());
        assert_eq!(vm.ending.as_deref(), Some(NOT_KNOWN), "{kind:?}");
    }

    for error in [did_not_start(), RemoteError::PortInUse { port: 7443 }] {
        // After a copy, a start that failed: the new daemon is there,
        // stopped.
        for kind in [Install, Upgrade, Reinstall] {
            for ran in [Ran::No, Ran::Answered] {
                let vm = at_the_start(
                    kind,
                    DaemonFound::Found(older()),
                    ran,
                    copied(),
                    error.clone(),
                );
                assert_eq!(
                    vm.ending.as_deref(),
                    Some("The new daemon is in place on build box, and is not running."),
                    "{kind:?} {ran:?} {error:?}"
                );
                assert_eq!(*row(&vm, START_STEP), failed(&said(&error)));
            }
        }
        // A restart: the daemon that ran was stopped, and did not start
        // again; where none ran, nothing was stopped.
        for ran in [Ran::Answered, Ran::Silent] {
            let vm = at_the_start(
                Restart,
                DaemonFound::Found(this()),
                ran,
                None,
                error.clone(),
            );
            assert_eq!(vm.ending.as_deref(), Some(STOPPED), "{ran:?} {error:?}");
        }
        let vm = at_the_start(
            Restart,
            DaemonFound::Found(this()),
            Ran::No,
            None,
            error.clone(),
        );
        assert_eq!(vm.ending, None, "{error:?}");
        assert_eq!(*row(&vm, START_STEP), failed(&said(&error)));
        // An upgrade that copied nothing beside a daemon that answered (an
        // older one, which it stopped to start this app's): stopped, and
        // not started again.
        let vm = at_the_start(
            Upgrade,
            DaemonFound::Found(this()),
            Ran::Answered,
            nothing_copied(),
            error.clone(),
        );
        assert_eq!(vm.ending.as_deref(), Some(STOPPED), "{error:?}");
        // A start that stopped nothing: its own sentence only. Nothing ran;
        // or an install, which stops none; or a daemon that did not answer,
        // which an upgrade that copies nothing does not stop.
        for (kind, ran) in [
            (Install, Ran::No),
            (Install, Ran::Answered),
            (Install, Ran::Silent),
            (Upgrade, Ran::No),
            (Upgrade, Ran::Silent),
        ] {
            let vm = at_the_start(
                kind,
                DaemonFound::Found(this()),
                ran,
                nothing_copied(),
                error.clone(),
            );
            assert_eq!(vm.ending, None, "{kind:?} {ran:?} {error:?}");
            assert_eq!(*row(&vm, START_STEP), failed(&said(&error)));
        }
    }

    // SSH's own failure, or an answer that could not be read: what runs
    // there now is not known, whatever the start was.
    for error in [
        RemoteError::SshTimedOut,
        RemoteError::SshMissing,
        RemoteError::SshFailed {
            last_line: "Connection reset by peer".into(),
        },
        RemoteError::BadAnswer("the start printed no lockfile".into()),
    ] {
        for (kind, daemon, ran, copy) in [
            (
                Upgrade,
                DaemonFound::Found(older()),
                Ran::Answered,
                copied(),
            ),
            (Restart, DaemonFound::Found(this()), Ran::Answered, None),
            (Restart, DaemonFound::Found(this()), Ran::No, None),
            (
                Install,
                DaemonFound::Found(this()),
                Ran::No,
                nothing_copied(),
            ),
        ] {
            let vm = at_the_start(kind, daemon, ran, copy, error.clone());
            assert_eq!(
                vm.ending.as_deref(),
                Some(NOT_KNOWN),
                "{kind:?} {ran:?} {error:?}"
            );
        }
    }
}

/// What the run is asked with comes from the same place as the question's
/// text: `nothing_runs` exactly where the question said nothing runs there
/// (it does not say the daemon stops) and the kind could stop one (an
/// Upgrade or a Reinstall); every other question of a kind that can stop
/// one says it stops. `Proceed` exactly where the question said the daemon
/// did not answer.
#[test]
fn a_run_is_asked_with_what_its_question_said() {
    let mut forward = ssh();
    forward.data_path = DataPathChoice::PortForward;
    for connection in [ssh(), forward] {
        for kind in [Install, Upgrade, Reinstall, Restart] {
            for unanswered in [false, true] {
                for runs_now in [false, true] {
                    for none_there in [false, true] {
                        for holds_open in [None, Some("Studio".to_owned())] {
                            let context = QuestionContext {
                                unanswered,
                                runs_now,
                                holds_open,
                                none_there,
                            };
                            let what = format!("{kind:?} {context:?}");
                            let (_, text, _) = confirm_texts(kind, NAME, &connection, &context);
                            let said_to = asked(kind, &context);
                            let can_stop = matches!(kind, Upgrade | Reinstall);
                            let says_it_stops = text.contains("The daemon there stops");
                            assert_eq!(
                                said_to.nothing_runs,
                                can_stop && !says_it_stops,
                                "{what}: {text}"
                            );
                            assert_eq!(
                                said_to.nothing_runs,
                                can_stop && none_there && !unanswered && !runs_now,
                                "{what}"
                            );
                            if !said_to.nothing_runs && kind != Install {
                                assert!(text.contains("stops"), "{what}: {text}");
                            }
                            assert_eq!(
                                said_to.unanswered,
                                if unanswered {
                                    Unanswered::Proceed
                                } else {
                                    Unanswered::Refuse
                                },
                                "{what}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_cancel_is_said_only_for_a_copy_it_ended() {
    let with = bundles();
    let context = context(false, &with);
    let t = Instant::now();
    let cancelled_copy = RemoteError::CopyFailed {
        last_line: "the copy was cancelled".into(),
    };

    // Offered while the copy runs, and at no other time.
    let mut vm = steps_vm(Install, NAME, true);
    assert!(!vm.cancel);
    for event in checked(machine_check(DaemonFound::Missing, None)) {
        vm.apply(&context, &event, t);
        assert!(!vm.cancel, "{event:?}");
    }
    assert!(!vm.offers_cancel());
    vm.apply(&context, &Running(Copy), t);
    assert!(vm.cancel);
    // Drawn only once the copy has told how far it is: a copy with nothing
    // to copy is told as running, then as done, and tells no progress.
    assert!(!vm.offers_cancel());
    vm.apply(
        &context,
        &Progress {
            done: 1_000_000,
            total: 48_000_000,
        },
        t,
    );
    assert!(vm.cancel);
    assert!(vm.offers_cancel());
    vm.apply(&context, &Failed(Copy, cancelled_copy.clone()), t);
    assert!(!vm.cancel);
    assert!(!vm.offers_cancel());
    vm.end(
        &context,
        Install,
        &Err((Copy, cancelled_copy.clone())),
        true,
    );
    assert_eq!(vm.rows[2].state, failed("Cancelled."));
    assert_eq!(CANCELLED_TEXT, "Cancelled.");
    assert_eq!(
        vm.ending.as_deref(),
        Some(
            "The copy was cancelled. Nothing was stopped or replaced on build box. The copy, or a \
             part of it, may be left in the daemon's folder there; the next copy tries to remove \
             it first."
        )
    );
    assert!(!vm.cancel && vm.ended && vm.try_again);
    assert_eq!(vm.rows[3].state, StepState::Pending);

    // A copy that ended well, then the start: never offered again.
    let copy_done = [
        Running(Copy),
        Done(Copy, StepNote::Copied { bytes: 48_000_000 }),
    ];
    let mut events = checked(machine_check(DaemonFound::Missing, None));
    events.extend(copy_done.clone());
    let mut vm = told(Install, &context, &events, t);
    assert!(!vm.cancel);
    vm.apply(&context, &Running(Start), t);
    assert!(!vm.cancel);

    // A cancel the run did not take (it came after the copy ended): the
    // run's own texts, and no "Cancelled.".
    let mut ok = vm.clone();
    ok.apply(&context, &Done(Start, StepNote::Started(info())), t);
    ok.end(&context, Install, &Ok(info()), true);
    assert_eq!(ok.ending, None);
    assert_eq!(ok.rows[2].state, StepState::Done(Some("48 MB".into())));
    assert!(!ok.try_again && ok.ended);
    let mut stopped = vm.clone();
    stopped.apply(&context, &Failed(Start, RemoteError::DidNotStop), t);
    stopped.end(
        &context,
        Install,
        &Err((Start, RemoteError::DidNotStop)),
        true,
    );
    assert_eq!(
        stopped.ending.as_deref(),
        Some("Nothing was replaced on build box: the daemon there did not stop, and still runs.")
    );
    assert_eq!(stopped.rows[2].state, StepState::Done(Some("48 MB".into())));
    for vm in [&ok, &stopped] {
        assert!(vm
            .rows
            .iter()
            .all(|row| row.state != failed(CANCELLED_TEXT)));
    }

    // A stop before the copy: no copy ran for a cancel to end.
    let mut events = checked(machine_check(DaemonFound::Missing, None));
    events.extend([Running(Copy), Failed(Copy, RemoteError::NoTar)]);
    let mut vm = told(Install, &context, &events, t);
    vm.end(&context, Install, &Err((Copy, RemoteError::NoTar)), true);
    assert_eq!(vm.rows[2].state, failed(&said(&RemoteError::NoTar)));
    assert_eq!(vm.ending.as_deref(), Some(NOTHING_CHANGED));

    // A restart has no copy: nothing to offer to cancel.
    let mut vm = steps_vm(Restart, NAME, false);
    vm.apply(&context, &Running(Copy), t);
    assert!(!vm.cancel);
}

#[test]
fn the_checks_warnings_join_the_steps_and_the_note_comes_once() {
    let with = bundles();
    let context = context(false, &with);
    let t = Instant::now();
    // A check with no agent program and no git.
    let mut check = machine_check(DaemonFound::Missing, None);
    check.tools = Ok(Tools::default());
    let vm = told(Install, &context, &checked(check.clone()), t);
    assert_eq!(
        vm.warnings,
        [git_missing_text(NAME), no_agent_program_text(NAME)]
    );
    assert_eq!(
        vm.warnings,
        check_warnings(NAME, &ssh(), false, &check, &with.roots, &this())
    );

    assert_eq!(
        install_sign_in_note("dev@build.example"),
        "The agent programs there need a sign-in: Sign-ins, on the Workspace card, says how and \
         checks it. To sign in: ssh dev@build.example, then run claude."
    );
    let mut vm = vm;
    vm.finished_install("dev@build.example", false);
    assert_eq!(vm.note, None);
    vm.finished_install("dev@build.example", true);
    assert_eq!(vm.note, Some(install_sign_in_note("dev@build.example")));
    let once = vm.clone();
    vm.finished_install("dev@build.example", true);
    assert_eq!(vm, once);
}

/// An Install with nothing to copy, on a machine whose daemon runs and did
/// not answer: every step is done, and the steps say that its version is
/// not known, once, whatever the kind.
#[test]
fn a_daemon_that_did_not_answer_is_said_among_the_warnings() {
    let with = bundles();
    let context = context(false, &with);
    let t = Instant::now();
    let check = machine_check(DaemonFound::Found(this()), Some(info()));
    let events = [
        Running(Ssh),
        Done(Ssh, StepNote::None),
        Running(Check),
        InstallEvent::Unanswered,
        Done(Check, StepNote::Machine(Box::new(check.clone()))),
        Running(Copy),
        Done(Copy, StepNote::AlreadyInstalled),
        Running(Start),
        Done(Start, StepNote::Started(info())),
    ];
    let mut vm = told(Install, &context, &events, t);
    vm.end(&context, Install, &Ok(info()), false);
    assert_eq!(
        vm.warnings,
        ["The daemon on build box is running and did not answer, so its version is not known."]
    );
    assert!(vm
        .rows
        .iter()
        .all(|row| matches!(row.state, StepState::Done(_))));
    assert_eq!(
        vm.rows[1].state,
        StepState::Done(Some(machine_text(&check)))
    );
    assert_eq!(vm.ending, None);

    // Told twice, said once; the same line for every kind.
    for kind in [Install, Upgrade, Reinstall, Restart] {
        let mut vm = steps_vm(kind, NAME, false);
        vm.apply(&context, &Running(Check), t);
        vm.apply(&context, &InstallEvent::Unanswered, t);
        vm.apply(&context, &InstallEvent::Unanswered, t);
        assert_eq!(
            vm.warnings,
            ["The daemon on build box is running and did not answer, so its version is not known."],
            "{kind:?}"
        );
    }
}

#[test]
fn the_held_banner_and_the_names_read_as_said() {
    assert_eq!(
        held_text("Upgrading the daemon on build box"),
        "Upgrading the daemon on build box: this app connects to the daemon there again when the \
         steps end."
    );
    assert_eq!(
        cancel_copy_label("build box"),
        "Cancel the copy to build box"
    );
    assert_eq!(
        try_again_label("Installing on build box"),
        "Try again: Installing on build box"
    );
    assert_eq!(
        close_label("Installing on build box"),
        "Close: Installing on build box"
    );
    assert_eq!(TRY_AGAIN_LABEL, "Try again");
    assert_eq!(CLOSE_LABEL, "Close");
    assert_eq!(UPGRADE_LABEL, "Upgrade…");
    assert_eq!(RESTART_LABEL, "Restart daemon…");
    assert_eq!(REINSTALL_LABEL, "Reinstall daemon…");
    assert_eq!(
        RUNS_ELSEWHERE_TEXT,
        "SmithAgents is already open on this computer. Install, upgrade, reinstall and restart in \
         the window opened first."
    );
    assert_eq!(SSH_STEP, "Connect over SSH");
    assert_eq!(CHECK_LABEL, "Check the machine");
    assert_eq!(COPY_STEP, "Copy the daemon");
    assert_eq!(START_STEP, "Start the daemon");
    assert_eq!(CONNECT_STEP, "Connect");

    // A row's name says its state in words, and its text when it has one.
    let t = Instant::now();
    let mut vm = steps_vm(Install, NAME, false);
    vm.rows = vec![
        StepRowVm {
            label: COPY_STEP,
            state: StepState::Pending,
        },
        StepRowVm {
            label: COPY_STEP,
            state: StepState::Running {
                text: None,
                since: t,
            },
        },
        StepRowVm {
            label: COPY_STEP,
            state: StepState::Done(Some("48 MB".into())),
        },
        StepRowVm {
            label: COPY_STEP,
            state: failed(CANCELLED_TEXT),
        },
    ];
    let later = t + Duration::from_secs(3);
    assert_eq!(
        (0..4).map(|n| vm.row_label(n, later)).collect::<Vec<_>>(),
        [
            "Copy the daemon: pending",
            "Copy the daemon: running, 3 s",
            "Copy the daemon: done, 48 MB",
            "Copy the daemon: failed, Cancelled.",
        ]
    );
    // A clock that went back never makes a negative time.
    assert_eq!(vm.row_text(1, t - Duration::from_secs(1)), "0 s");
    assert_eq!(vm.row_text(9, later), "");
    assert_eq!(vm.row_label(9, later), "");
}

/// The module is pure: no window, no runtime, no clock read, no
/// environment, no file of its own, and nothing logged. Its code (not its
/// comments) names none of them.
#[test]
fn the_module_is_pure_and_logs_nothing() {
    let source = include_str!("../src/install_vm.rs");
    let code: String = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    for word in [
        "gpui",
        "tokio",
        "Instant::now",
        "SystemTime",
        "std::env",
        "env::var",
        "std::fs",
        "File::",
        "tracing",
        "log::",
        "println!",
        "eprintln!",
        "dbg!",
        "thread::",
    ] {
        assert!(!code.contains(word), "install_vm's code names {word}");
    }
}

#[test]
fn a_run_that_ended_without_an_answer_says_no_more_than_is_known() {
    let with = bundles();
    let context = context(false, &with);
    let t = Instant::now();
    const NO_ANSWER: &str = "The steps on build box ended without an answer.";
    const NOTHING_CHANGED: &str = "Nothing was changed on build box.";
    const NOT_KNOWN: &str = "What runs on build box now is not known. Check the machine, on this \
                             runtime's row, says what is there.";
    let check = || machine_check(DaemonFound::Found(older()), Some(info()));
    // The steps of `kind` after `events`, their work then gone: the row of
    // `step` reads failed, and every other row as it was.
    let gone = |kind: InstallKind, events: &[InstallEvent], step: &str| {
        let before = told(kind, &context, events, t);
        let mut vm = before.clone();
        vm.ended_without_answer(&context, kind);
        assert!(vm.ended && vm.try_again && !vm.cancel);
        for (was, is) in before.rows.iter().zip(&vm.rows) {
            if is.label == step {
                assert_eq!(is.state, failed(NO_ANSWER));
            } else {
                assert_eq!(was, is);
            }
        }
        vm.ending
    };

    // Before anything was told, and while SSH or the check ran: only what
    // reads the machine had run.
    assert_eq!(
        gone(Upgrade, &[], SSH_STEP).as_deref(),
        Some(NOTHING_CHANGED)
    );
    assert_eq!(
        gone(Upgrade, &[Running(Ssh)], SSH_STEP).as_deref(),
        Some(NOTHING_CHANGED)
    );
    assert_eq!(
        gone(
            Restart,
            &[Running(Ssh), Done(Ssh, StepNote::None), Running(Check)],
            CHECK_LABEL
        )
        .as_deref(),
        Some(NOTHING_CHANGED)
    );

    // While the copy ran: nothing was stopped or replaced, and a part of
    // the copy may be left. The same once the check is done and the copy
    // not yet told.
    let mut copying = checked(check());
    let left = gone(Upgrade, &copying, COPY_STEP);
    assert_eq!(
        left.as_deref(),
        Some(
            "Nothing was stopped or replaced on build box. A part of the copy may be left in \
             the daemon's folder there; the next copy tries to remove it first."
        )
    );
    copying.push(Running(Copy));
    assert_eq!(gone(Upgrade, &copying, COPY_STEP), left);

    // While the start ran, after a copy or of a restart: what runs there
    // now is not known, whatever ran at the check.
    copying.extend([
        Done(Copy, StepNote::Copied { bytes: 48_000_000 }),
        Running(Start),
    ]);
    assert_eq!(
        gone(Upgrade, &copying, START_STEP).as_deref(),
        Some(NOT_KNOWN)
    );
    let mut restarting = checked(check());
    restarting.push(Running(Start));
    assert_eq!(
        gone(Restart, &restarting, START_STEP).as_deref(),
        Some(NOT_KNOWN)
    );

    // Every step told done, and the run's own answer never came: the start
    // reads so, and nothing is claimed of what runs there.
    restarting.push(Done(Start, StepNote::Started(info())));
    assert_eq!(
        gone(Restart, &restarting, START_STEP).as_deref(),
        Some(NOT_KNOWN)
    );
}

#[test]
fn the_log_says_how_much_it_shows() {
    assert_eq!(
        daemon_log_caption(&DaemonLog {
            lines: vec!["a".into(); 200],
            bytes: Some(34_000_000)
        }),
        "The last 200 lines of run/daemon.log, which holds 34 MB in all."
    );
    assert_eq!(
        daemon_log_caption(&DaemonLog {
            lines: vec![],
            bytes: Some(0)
        }),
        "The log is empty."
    );
    assert_eq!(daemon_log_title("build box"), "Daemon log of build box");

    // Fewer lines than the most it shows: their number, as it is; one line
    // is said as one. The size is the module's own size text, which reads
    // at least "1 MB": of a file that holds less, no size is claimed.
    assert_eq!(
        daemon_log_caption(&DaemonLog {
            lines: vec!["started".into(), "[hidden]".into()],
            bytes: Some(10)
        }),
        "The last 2 lines of run/daemon.log."
    );
    assert_eq!(
        daemon_log_caption(&DaemonLog {
            lines: vec!["started".into(), "[hidden]".into()],
            bytes: Some(999_999)
        }),
        "The last 2 lines of run/daemon.log."
    );
    assert_eq!(
        daemon_log_caption(&DaemonLog {
            lines: vec!["started".into()],
            bytes: Some(0)
        }),
        "The last line of run/daemon.log."
    );
    assert_eq!(
        daemon_log_caption(&DaemonLog {
            lines: vec!["started".into(), "[hidden]".into()],
            bytes: Some(1_000_000)
        }),
        "The last 2 lines of run/daemon.log, which holds 1 MB in all."
    );
    assert_eq!(
        daemon_log_caption(&DaemonLog {
            lines: vec!["started".into()],
            bytes: Some(2_500_000_000)
        }),
        "The last line of run/daemon.log, which holds 3 GB in all."
    );
    assert_eq!(size_text(2_500_000_000), "3 GB");
    // A size that was not read is not said.
    assert_eq!(
        daemon_log_caption(&DaemonLog {
            lines: vec!["a".into(); 3],
            bytes: None
        }),
        "The last 3 lines of run/daemon.log."
    );
    assert_eq!(
        daemon_log_caption(&DaemonLog {
            lines: vec![],
            bytes: None
        }),
        "The log is empty."
    );

    // The menu's item, the view's promise, and the names of what is new.
    assert_eq!(LOG_LABEL, "Show daemon log");
    assert_eq!(
        LOG_NOTE_TEXT,
        "The daemon writes a secret's value it knows as [secret], except as the plugins guide's \
         \"What masking cannot do\" says, and its log can name a secret's variable or command. \
         This view also hides runs of 64 or more hex digits, and SmithAgents keeps none of these \
         lines."
    );
    assert_eq!(show_log_label(NAME), "Show daemon log of build box");
    let since = Instant::now();
    assert_eq!(
        log_reading_text(since, since + Duration::from_secs(12)),
        "Show daemon log · 12 s"
    );
    assert_eq!(
        log_reading_text(since + Duration::from_secs(1), since),
        "Show daemon log · 0 s"
    );
    assert_eq!(
        log_no_answer_text(NAME),
        "The read of the daemon log of build box ended without an answer. Nothing was changed \
         there."
    );
}
