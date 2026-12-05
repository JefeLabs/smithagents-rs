//! The steps of an install, an upgrade, a reinstall and a restart
//! (`run_install`), and what stops one (`install_stops`): against a scripted
//! `Remote`, which runs no `ssh` and records what it was asked, and end to
//! end against `fake-ssh` and a fake remote machine (a scratch folder) with
//! the real daemon, run with fake-claude. The real `ssh` is never run.
//! Bundles are folders of a test's scratch, never the app's own daemons
//! folder.
//!
//! What must hold, each pinned here: nothing on the other machine is
//! stopped, replaced or written before every check passed; the daemon's
//! copy is put in its place (`activate`) only right after a copy that
//! answered Ok in the same run; a newer daemon is never replaced by any
//! kind of run; a copy that fails leaves the running daemon running; and
//! each step is told once as running and once as ended, in order, nothing
//! after a failure; a daemon that runs there and did not answer, in a run
//! that goes on, is told once, right before the check is done; and a run
//! whose question said that nothing ran there stops nothing when a daemon
//! does.

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use smithagents_client::remote::{
    install_stops, run_install, tar_len, BinFolder, BinOthers, Bundle, BundleRoots, Connector,
    DaemonFound, InstallEvent, InstallKind, MachineCheck, PathInUse, Remote, RemoteError,
    SshRemote, Step, StepNote, Unanswered,
};
use smithagents_core::daemon::{read_lockfile, DaemonInfo, DaemonVersion};

use common::{
    connect_patiently, https_on, machine_check, pid_alive, runs_the_daemon_of, scripted_config,
    Asked, FakeRemote, ScriptedRemote,
};
use InstallEvent::{Done, Failed, Progress, Running};
use InstallKind::{Install, Reinstall, Restart, Upgrade};
use Step::{Check, Copy, Ssh, Start};

/// Bounds each wait: a hang is a failure, not a stuck run.
const PATIENCE: Duration = Duration::from_secs(60);

/// What `install_stops` says when nothing would stop a run.
const NONE: [RemoteError; 0] = [];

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

/// The lockfile of a daemon running there as `pid`.
fn info(pid: u32) -> DaemonInfo {
    DaemonInfo {
        pid,
        port: 50123,
        token: "made-up-token".into(),
        version: this().version,
        tls: None,
    }
}

/// Where bundles are looked for: `<scratch>/daemons`, holding, when `bytes`
/// is given, `linux-x86_64/smithagentsd` of that many bytes (the kind of
/// machine [`machine_check`] describes) and nothing else.
fn daemons(bytes: Option<u64>) -> (tempfile::TempDir, BundleRoots) {
    let scratch = tempfile::tempdir().unwrap();
    let daemons_dir = scratch.path().join("daemons");
    std::fs::create_dir(&daemons_dir).unwrap();
    if let Some(bytes) = bytes {
        let kind = daemons_dir.join("linux-x86_64");
        std::fs::create_dir(&kind).unwrap();
        std::fs::File::create(kind.join("smithagentsd"))
            .unwrap()
            .set_len(bytes)
            .unwrap();
    }
    let roots = BundleRoots {
        own: None,
        daemons_dir,
    };
    (scratch, roots)
}

/// The bundle [`daemons`] put there.
fn the_bundle(bundles: &BundleRoots) -> Bundle {
    Bundle::read(&bundles.daemons_dir.join("linux-x86_64")).unwrap()
}

/// A scripted remote whose check of the machine answers `check`, and whose
/// every other call answers well: a run that asks one it should not is
/// seen in what it was asked, not in a panic.
fn remote_with(check: MachineCheck) -> Arc<ScriptedRemote> {
    let remote = ScriptedRemote::new(scripted_config(None, None));
    remote.answer_machine_checks(vec![Ok(check)]);
    remote.answer_copies(vec![Ok(())]);
    remote.answer_activates(vec![Ok(info(5151))]);
    remote.answer_stops(vec![Ok(())]);
    remote.answer_starts(vec![Ok(info(6161))]);
    remote
}

/// `future`, which must be one another thread can run: the app runs the
/// steps on a runtime of its own.
fn sent<F: Future + Send>(future: F) -> F {
    future
}

/// What the owner was asked: `unanswered`, and whether the question said
/// that nothing runs there.
fn asked(unanswered: Unanswered, nothing_runs: bool) -> smithagents_client::remote::Asked {
    smithagents_client::remote::Asked {
        unanswered,
        nothing_runs,
    }
}

/// `run_install` of `kind` on `remote` for this build, with every event it
/// told, in order: a daemon running there that does not answer is not
/// stopped ([`Unanswered::Refuse`]), and the question did not say that
/// nothing runs there.
async fn run(
    remote: &dyn Remote,
    kind: InstallKind,
    bundles: &BundleRoots,
) -> (Result<DaemonInfo, (Step, RemoteError)>, Vec<InstallEvent>) {
    run_with(remote, kind, bundles, Unanswered::Refuse).await
}

/// [`run`], with what the run does with a daemon running there that does
/// not answer.
async fn run_with(
    remote: &dyn Remote,
    kind: InstallKind,
    bundles: &BundleRoots,
    unanswered: Unanswered,
) -> (Result<DaemonInfo, (Step, RemoteError)>, Vec<InstallEvent>) {
    run_asked(remote, kind, bundles, asked(unanswered, false)).await
}

/// [`run`], with all the owner was asked.
async fn run_asked(
    remote: &dyn Remote,
    kind: InstallKind,
    bundles: &BundleRoots,
    asked: smithagents_client::remote::Asked,
) -> (Result<DaemonInfo, (Step, RemoteError)>, Vec<InstallEvent>) {
    let events = Mutex::new(Vec::new());
    let answer = sent(run_install(
        remote,
        kind,
        bundles,
        &this(),
        asked,
        &|event| events.lock().unwrap().push(event),
    ))
    .await;
    (answer, events.into_inner().unwrap())
}

/// `events` without the copy's progress.
fn steps(events: &[InstallEvent]) -> Vec<InstallEvent> {
    events
        .iter()
        .filter(|event| !matches!(event, Progress { .. }))
        .cloned()
        .collect()
}

/// The events of a run of `kind` tell each of its steps, in its order, as
/// running and then as done or failed, once each; the copy's progress comes
/// only between the copy's two; a daemon that did not answer, at most once,
/// while the check runs and right before it is done (so never in a run that
/// ends at the check); a failure is the last event.
fn assert_told_in_order(events: &[InstallEvent], kind: InstallKind) {
    let mut due = kind.steps().iter();
    let mut told = events.iter();
    let mut unanswered = 0;
    while let Some(event) = told.next() {
        let Running(step) = event else {
            panic!("{event:?} where a step's start was due: {events:?}");
        };
        assert_eq!(Some(step), due.next(), "{events:?}");
        loop {
            match told.next() {
                Some(Progress { .. }) if *step == Copy => {}
                Some(InstallEvent::Unanswered) if *step == Check => {
                    unanswered += 1;
                    assert_eq!(unanswered, 1, "told twice: {events:?}");
                    assert!(
                        matches!(told.as_slice().first(), Some(Done(Check, _))),
                        "not right before the check is done: {events:?}"
                    );
                }
                Some(Done(done, _)) if done == step => break,
                Some(Failed(failed, _)) if failed == step => {
                    assert_eq!(told.next(), None, "told after a failure: {events:?}");
                    return;
                }
                other => panic!("{other:?} after Running({step:?}): {events:?}"),
            }
        }
    }
    assert_eq!(due.next(), None, "a step never told: {events:?}");
}

#[tokio::test]
async fn an_install_runs_its_four_steps_in_order() {
    let check = machine_check(DaemonFound::Missing, None);
    let remote = remote_with(check.clone());
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let bytes = tar_len(&the_bundle(&bundles));
    let (answer, events) = run(&*remote, Install, &bundles).await;
    assert_eq!(answer, Ok(info(5151)));
    assert_eq!(
        steps(&events),
        [
            Running(Ssh),
            Done(Ssh, StepNote::None),
            Running(Check),
            Done(Check, StepNote::Machine(Box::new(check))),
            Running(Copy),
            Done(Copy, StepNote::Copied { bytes }),
            Running(Start),
            Done(Start, StepNote::Started(info(5151))),
        ]
    );
    assert_told_in_order(&events, Install);
    assert_eq!(
        remote.asked(),
        [Asked::CheckMachine, Asked::Copy, Asked::Activate]
    );
    for kind in [Install, Upgrade, Reinstall] {
        assert_eq!(kind.steps(), [Ssh, Check, Copy, Start], "{kind:?}");
    }
    assert_eq!(Restart.steps(), [Ssh, Check, Start]);
}

/// Nothing copied in a run, nothing put in the daemon's place: a `bin.new`
/// an earlier run left there is never activated by a run that did not copy.
#[tokio::test]
async fn the_right_daemon_is_not_copied_again() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    for (kind, running) in [
        (Install, None),
        (Upgrade, None),
        (Install, Some(info(4242))),
        (Upgrade, Some(info(4242))),
    ] {
        let remote = remote_with(machine_check(DaemonFound::Found(this()), running.clone()));
        let (answer, events) = run(&*remote, kind, &bundles).await;
        assert_eq!(answer, Ok(info(6161)), "{kind:?} {running:?}");
        assert!(
            steps(&events).contains(&Done(Copy, StepNote::AlreadyInstalled)),
            "{events:?}"
        );
        assert_told_in_order(&events, kind);
        // The daemon running there, when one does, is asked what it is: it
        // answers this app's version.
        let asked = match running {
            Some(_) => vec![Asked::CheckMachine, Asked::AskRunning, Asked::Start],
            None => vec![Asked::CheckMachine, Asked::Start],
        };
        assert_eq!(remote.asked(), asked, "{kind:?}");
    }

    let remote = remote_with(machine_check(DaemonFound::Found(this()), Some(info(4242))));
    let (answer, events) = run(&*remote, Reinstall, &bundles).await;
    assert_eq!(answer, Ok(info(5151)));
    assert_told_in_order(&events, Reinstall);
    assert_eq!(
        remote.asked(),
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Copy,
            Asked::Activate
        ]
    );
}

#[tokio::test]
async fn a_newer_daemon_is_never_replaced() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let refusal = RemoteError::Newer {
        running: newer(),
        needed: this(),
    };
    for kind in [Install, Upgrade, Reinstall, Restart] {
        for running in [None, Some(info(4242))] {
            let check = machine_check(DaemonFound::Found(newer()), running);
            assert_eq!(
                install_stops(&check, kind, &bundles, &this()).first(),
                Some(&refusal),
                "{kind:?}"
            );
            let remote = remote_with(check);
            let (answer, events) = run(&*remote, kind, &bundles).await;
            assert_eq!(answer, Err((Check, refusal.clone())), "{kind:?}");
            assert_eq!(events.last(), Some(&Failed(Check, refusal.clone())));
            assert_told_in_order(&events, kind);
            // Nothing copied, nothing stopped, nothing started.
            assert_eq!(remote.asked(), [Asked::CheckMachine], "{kind:?}");
        }
    }
}

#[tokio::test]
async fn an_install_on_an_older_daemon_asks_for_the_upgrade() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let check = machine_check(DaemonFound::Found(older()), Some(info(4242)));
    let remote = remote_with(check.clone());
    let (answer, events) = run(&*remote, Install, &bundles).await;
    let older_one = RemoteError::Older {
        running: older(),
        needed: this(),
    };
    assert_eq!(answer, Err((Check, older_one)));
    assert_told_in_order(&events, Install);
    assert_eq!(remote.asked(), [Asked::CheckMachine]);

    let remote = remote_with(check);
    let (answer, events) = run(&*remote, Upgrade, &bundles).await;
    assert_eq!(answer, Ok(info(5151)));
    assert_told_in_order(&events, Upgrade);
    assert_eq!(
        remote.asked(),
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Copy,
            Asked::Activate
        ]
    );

    // An upgrade where nothing is installed installs; a daemon that cannot
    // be used is replaced by an install.
    for (kind, daemon) in [
        (Upgrade, DaemonFound::Missing),
        (Install, DaemonFound::Unusable),
        (Upgrade, DaemonFound::Unusable),
    ] {
        let remote = remote_with(machine_check(daemon.clone(), None));
        let (answer, _) = run(&*remote, kind, &bundles).await;
        assert_eq!(answer, Ok(info(5151)), "{kind:?} {daemon:?}");
        assert_eq!(
            remote.asked(),
            [Asked::CheckMachine, Asked::Copy, Asked::Activate],
            "{kind:?} {daemon:?}"
        );
    }
}

/// Which script each call of `calls` ran: stdin scripts run
/// `sh -s -- '<nonce>' ...`, `copy` runs `sh -c '...' smithagents ...`,
/// and a port-forward (`-N`) runs none (`"forward"`).
fn scripts_run(calls: &[Vec<String>]) -> Vec<&'static str> {
    let mut seen_copy = false;
    calls
        .iter()
        .map(|call| {
            if call.iter().any(|arg| arg == "-N") {
                return "forward";
            }
            let command = call.last().unwrap();
            if command.starts_with("sh -c ") {
                seen_copy = true;
                return "copy";
            }
            if command.starts_with("sh -s -- ") {
                if call.windows(2).any(|w| w == ["-o", "ControlPath=none"]) {
                    return "own connection";
                }
                // Count single-quoted arguments after `sh -s --`:
                // check/stop/log: 2, start: 3, tools/machine/activate: 4.
                let rest = &command["sh -s -- ".len()..];
                let mut parts = Vec::new();
                let mut cur = rest;
                while let Some(stripped) = cur.strip_prefix('\'') {
                    if let Some(end) = stripped.find('\'') {
                        parts.push(&stripped[..end]);
                        cur = stripped[end + 1..].trim_start();
                    } else {
                        break;
                    }
                }
                return match parts.len() {
                    4 if parts[1] == "/opt/homebrew/bin" => "tools",
                    4 if seen_copy => "activate",
                    4 => "machine",
                    3 => "start",
                    2 => "check",
                    _ => "another",
                };
            }
            "another"
        })
        .collect()
}

/// `<scratch>/daemons` of `fake`, with `bundle`'s folder moved there as
/// `<os>-<arch>` of this computer's kind: the fake remote is this computer,
/// so its check names that kind.
fn daemons_holding(fake: &FakeRemote, bundle: Bundle) -> BundleRoots {
    let daemons_dir = fake.scratch().join("daemons");
    std::fs::create_dir_all(&daemons_dir).unwrap();
    let kind = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    std::fs::rename(&bundle.folder, daemons_dir.join(kind)).unwrap();
    BundleRoots {
        own: None,
        daemons_dir,
    }
}

/// The daemon of `remote` started, the start asked again while it answers
/// that the daemon is still starting (as the link asks), for up to a
/// minute.
async fn start_patiently(remote: &SshRemote, fake: &FakeRemote, home: &Path) -> DaemonInfo {
    let deadline = Instant::now() + PATIENCE;
    loop {
        match remote.start().await {
            Ok(info) => return info,
            Err(RemoteError::DidNotStart { exit: None, .. }) if Instant::now() < deadline => {}
            Err(e) => panic!("the start failed: {e:?}; daemon log:\n{}", fake.log(home)),
        }
    }
}

#[tokio::test]
async fn an_upgrade_whose_copy_fails_leaves_the_old_daemon_running() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let remote = remote_with(machine_check(DaemonFound::Found(older()), Some(info(4242))));
    let failed = RemoteError::CopyFailed {
        last_line: "tar: write error".into(),
    };
    remote.answer_copies(vec![Err(failed.clone())]);
    let (answer, events) = run(&*remote, Upgrade, &bundles).await;
    assert_eq!(answer, Err((Copy, failed.clone())));
    assert_eq!(events.last(), Some(&Failed(Copy, failed)));
    assert_told_in_order(&events, Upgrade);
    assert_eq!(
        remote.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Copy]
    );

    // End to end: a copy that runs there and is refused there.
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let remote = SshRemote::new(fake.config(None));
    let running = start_patiently(&remote, &fake, &home).await;
    let program = home.join("bin").join("smithagentsd");
    let before = std::fs::read(&program).unwrap();
    let bundles = daemons_holding(&fake, fake.bundle_script("smithagentsd 0.1.0 protocol 99"));
    let folder = bundles.daemons_dir.join(format!(
        "{}-{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    let calls_before = fake.ssh().calls().len();
    let (answer, events) = run(&remote, Reinstall, &bundles).await;
    assert_eq!(
        answer,
        Err((
            Copy,
            RemoteError::WrongBundle {
                folder,
                got: Some("smithagentsd 0.1.0 protocol 99".into()),
                needed: this(),
            }
        ))
    );
    assert_told_in_order(&events, Reinstall);
    assert!(pid_alive(running.pid));
    assert_eq!(read_lockfile(&home).unwrap(), Some(running));
    assert_eq!(std::fs::read(&program).unwrap(), before);
    assert!(!home.join("bin.new").exists());
    // The daemon running there was asked what it is, over a port-forward
    // of the question's own, before the copy.
    assert_eq!(
        scripts_run(&fake.ssh().calls()[calls_before..]),
        ["machine", "tools", "own connection", "forward", "copy"]
    );
}

/// Every file under `dir`, relative to it, with its bytes, in order.
fn files_of(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    names.sort();
    for path in names {
        if path.is_dir() {
            found.extend(files_of(&path));
        } else {
            found.push((path.clone(), std::fs::read(&path).unwrap()));
        }
    }
    found
}

/// A `bin` in the chosen folder that is not SmithAgents' own (here it holds
/// the daemon and a program of the owner's: an owner who put the daemon on
/// their `PATH` by hand, in a folder they share): a reinstall stops before
/// a byte is copied, that `bin` is as it was, and its daemon runs on. Taken
/// away, the program leaves a folder that is SmithAgents' own, and the same
/// reinstall goes through.
#[tokio::test]
async fn a_reinstall_never_touches_a_bin_that_is_not_smithagents_own() {
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let remote = SshRemote::new(fake.config(None));
    let running = start_patiently(&remote, &fake, &home).await;
    let bin = home.join("bin");
    std::fs::write(bin.join("tool"), "#!/bin/sh\necho tool\n").unwrap();
    let before = files_of(&bin);
    let bundles = daemons_holding(&fake, fake.bundle_of_this_daemon());
    let calls_before = fake.ssh().calls().len();
    let (answer, events) = run(&remote, Reinstall, &bundles).await;
    assert_eq!(
        answer,
        Err((
            Copy,
            RemoteError::StrayInBin {
                names: vec!["tool".into()],
                count: 1
            }
        ))
    );
    assert_told_in_order(&events, Reinstall);
    assert_eq!(
        scripts_run(&fake.ssh().calls()[calls_before..]),
        ["machine", "tools", "own connection"]
    );
    assert_eq!(files_of(&bin), before);
    assert!(!home.join("bin.new").exists() && !home.join("bin.part").exists());
    assert!(pid_alive(running.pid));
    assert_eq!(read_lockfile(&home).unwrap(), Some(running.clone()));

    std::fs::remove_file(bin.join("tool")).unwrap();
    let (answer, events) = run(&remote, Reinstall, &bundles).await;
    assert_told_in_order(&events, Reinstall);
    match answer {
        Ok(info) => assert!(runs_the_daemon_of(info.pid, &home)),
        // Still starting when the activation stopped waiting for it.
        Err((Start, RemoteError::DidNotStart { exit: None, .. })) => {}
        Err(e) => panic!(
            "the reinstall failed: {e:?}; daemon log:\n{}",
            fake.log(&home)
        ),
    }
    assert!(!pid_alive(running.pid));
    assert!(bin.join("plugins/fixture/plugin.toml").is_file());
}

#[tokio::test]
async fn install_stops_names_every_stop_in_order() {
    let mut check = machine_check(DaemonFound::Missing, None);
    check.machine.tar = false;
    check.machine.writable = Some(false);
    check.machine.bin = Some(BinFolder::NotOurs);
    check.machine.free_bytes = Some(10_000_000);
    let (_none, no_bundle) = daemons(None);
    let no_daemon = RemoteError::NoBundle {
        os: "linux".into(),
        arch: "x86_64".into(),
        folder: Some(no_bundle.daemons_dir.join("linux-x86_64")),
    };
    assert_eq!(
        install_stops(&check, Install, &no_bundle, &this()),
        [
            RemoteError::NoTar,
            RemoteError::NotWritable,
            RemoteError::ForeignBin,
            no_daemon
        ]
    );
    let remote = remote_with(check.clone());
    let (answer, events) = run(&*remote, Install, &no_bundle).await;
    assert_eq!(answer, Err((Copy, RemoteError::NoTar)));
    assert_told_in_order(&events, Install);
    assert_eq!(remote.asked(), [Asked::CheckMachine]);

    // With a bundle of 48 MB and 120 MB free, the rest fine.
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let mut roomless = machine_check(DaemonFound::Missing, None);
    roomless.machine.free_bytes = Some(120_000_000);
    let no_room = RemoteError::NoRoom {
        free: 120_000_000,
        needed: 148_000_000,
    };
    assert_eq!(
        install_stops(&roomless, Install, &bundles, &this()),
        std::slice::from_ref(&no_room)
    );
    let remote = remote_with(roomless.clone());
    let (answer, _) = run(&*remote, Install, &bundles).await;
    assert_eq!(answer, Err((Copy, no_room)));
    assert_eq!(remote.asked(), [Asked::CheckMachine]);
    // Exactly enough is enough; free space not read stops nothing.
    roomless.machine.free_bytes = Some(148_000_000);
    assert_eq!(install_stops(&roomless, Install, &bundles, &this()), NONE);
    roomless.machine.free_bytes = None;
    assert_eq!(install_stops(&roomless, Install, &bundles, &this()), NONE);
    // Whether the home can be written, not read: nothing stops.
    roomless.machine.writable = None;
    assert_eq!(install_stops(&roomless, Install, &bundles, &this()), NONE);
    // A `bin` that is SmithAgents' own, none, or one not read: nothing
    // stops. One that is not stops the copy, alone.
    for bin in [Some(BinFolder::Ours), Some(BinFolder::Absent), None] {
        roomless.machine.bin = bin;
        assert_eq!(
            install_stops(&roomless, Install, &bundles, &this()),
            NONE,
            "{bin:?}"
        );
    }
    roomless.machine.bin = Some(BinFolder::NotOurs);
    assert_eq!(
        install_stops(&roomless, Install, &bundles, &this()),
        [RemoteError::ForeignBin]
    );
    let remote = remote_with(roomless.clone());
    let (answer, events) = run(&*remote, Install, &bundles).await;
    assert_eq!(answer, Err((Copy, RemoteError::ForeignBin)));
    assert_told_in_order(&events, Install);
    assert_eq!(remote.asked(), [Asked::CheckMachine]);
    // One that holds the daemon's program and entries of the owner's: the
    // stop names them, in ForeignBin's place. Without the program there, it
    // is ForeignBin still.
    let others = |has_daemon| BinOthers {
        has_daemon,
        names: vec![".DS_Store".into()],
        count: 1,
    };
    let stray = RemoteError::StrayInBin {
        names: vec![".DS_Store".into()],
        count: 1,
    };
    roomless.machine.bin_others = Some(others(true));
    assert_eq!(
        install_stops(&roomless, Install, &bundles, &this()),
        std::slice::from_ref(&stray)
    );
    let remote = remote_with(roomless.clone());
    let (answer, events) = run(&*remote, Install, &bundles).await;
    assert_eq!(answer, Err((Copy, stray.clone())));
    assert_told_in_order(&events, Install);
    assert_eq!(remote.asked(), [Asked::CheckMachine]);
    roomless.machine.bin_others = Some(others(false));
    assert_eq!(
        install_stops(&roomless, Install, &bundles, &this()),
        [RemoteError::ForeignBin]
    );
    // Where nothing there can tell what is mounted in the home, the copy
    // stops before a byte is sent, and before what bin is.
    roomless.machine.bin_others = None;
    roomless.machine.bin = Some(BinFolder::Ours);
    roomless.machine.mounts_known = false;
    assert_eq!(
        install_stops(&roomless, Install, &bundles, &this()),
        [RemoteError::CannotTellMounts]
    );
    let remote = remote_with(roomless.clone());
    let (answer, events) = run(&*remote, Install, &bundles).await;
    assert_eq!(answer, Err((Copy, RemoteError::CannotTellMounts)));
    assert_told_in_order(&events, Install);
    assert_eq!(remote.asked(), [Asked::CheckMachine]);
    roomless.machine.bin = Some(BinFolder::NotOurs);
    assert_eq!(
        install_stops(&roomless, Install, &bundles, &this()),
        [RemoteError::CannotTellMounts, RemoteError::ForeignBin]
    );

    // In the order the steps meet them: the check's, then the copy's.
    let mut older_one = check.clone();
    older_one.check.daemon = DaemonFound::Found(older());
    let stops = install_stops(&older_one, Install, &bundles, &this());
    let in_order = |bin_stop: RemoteError| {
        vec![
            RemoteError::Older {
                running: older(),
                needed: this(),
            },
            RemoteError::NoTar,
            RemoteError::NotWritable,
            bin_stop,
            RemoteError::NoRoom {
                free: 10_000_000,
                needed: 148_000_000,
            },
        ]
    };
    assert_eq!(stops, in_order(RemoteError::ForeignBin));
    older_one.machine.bin_others = Some(others(true));
    assert_eq!(
        install_stops(&older_one, Install, &bundles, &this()),
        in_order(stray)
    );
    // The copy's stops only when a copy is needed: never for a restart,
    // not for this app's daemon, always for a reinstall.
    let mut this_one = check.clone();
    this_one.check.daemon = DaemonFound::Found(this());
    for kind in [Install, Upgrade, Restart] {
        assert_eq!(
            install_stops(&this_one, kind, &no_bundle, &this()),
            NONE,
            "{kind:?}"
        );
    }
    assert_eq!(
        install_stops(&this_one, Reinstall, &no_bundle, &this())[0],
        RemoteError::NoTar
    );
    // A restart replaces nothing: it needs this app's daemon there.
    for (daemon, stop) in [
        (DaemonFound::Missing, RemoteError::NotInstalled),
        (DaemonFound::Unusable, RemoteError::Unusable),
        (
            DaemonFound::Found(older()),
            RemoteError::Older {
                running: older(),
                needed: this(),
            },
        ),
    ] {
        let mut restart = check.clone();
        restart.check.daemon = daemon;
        assert_eq!(
            install_stops(&restart, Restart, &no_bundle, &this()),
            std::slice::from_ref(&stop)
        );
        let remote = remote_with(restart);
        let (answer, events) = run(&*remote, Restart, &no_bundle).await;
        assert_eq!(answer, Err((Check, stop)));
        assert_told_in_order(&events, Restart);
        assert_eq!(remote.asked(), [Asked::CheckMachine]);
    }
    // A kind of machine whose names cannot name a folder.
    let mut odd = machine_check(DaemonFound::Missing, None);
    odd.check.os = "Linux/../x".into();
    assert_eq!(
        install_stops(&odd, Install, &no_bundle, &this()),
        [RemoteError::NoBundle {
            os: "Linux/../x".into(),
            arch: "x86_64".into(),
            folder: None
        }]
    );
    // Its words, as long and as odd as that machine printed them, are kept
    // as one line of 32 characters each: the event of the step that failed
    // prints them. (The check's own report keeps them as they came.)
    odd.check.os = format!("os\u{1b}[31m\u{202e}{}", "x".repeat(1024 * 1024));
    odd.check.arch = "arch\nnext".into();
    let [RemoteError::NoBundle { os, arch, .. }] =
        &install_stops(&odd, Install, &no_bundle, &this())[..]
    else {
        panic!("not NoBundle alone");
    };
    assert_eq!(os, &format!("os [31m {}\u{2026}", "x".repeat(23)));
    assert_eq!(arch, "arch next");
    let remote = remote_with(odd);
    let (_, events) = run(&*remote, Install, &no_bundle).await;
    let Some(failed @ Failed(Copy, RemoteError::NoBundle { .. })) = events.last() else {
        panic!("the run did not fail at the copy");
    };
    assert!(format!("{failed:?}").len() < 512);
}

/// A bundle that cannot be copied says which file, relative to its folder,
/// and why, and nothing of this computer's paths but the folder.
#[tokio::test]
async fn a_bundle_that_cannot_be_copied_says_which_file_and_why() {
    use std::os::unix::fs::PermissionsExt;
    let check = machine_check(DaemonFound::Missing, None);
    let (_scratch, bundles) = daemons(Some(1_000_000));
    let folder = bundles.daemons_dir.join("linux-x86_64");
    let plugins = folder.join("plugins");
    std::fs::create_dir(&plugins).unwrap();
    std::os::unix::fs::symlink("/path/to/elsewhere", plugins.join("x")).unwrap();
    let link = RemoteError::BadBundle {
        path: folder.clone(),
        reason: "plugins/x: is not a plain file or folder where one belongs".into(),
    };
    assert_eq!(
        install_stops(&check, Install, &bundles, &this()),
        std::slice::from_ref(&link)
    );
    let remote = remote_with(check.clone());
    let (answer, _) = run(&*remote, Install, &bundles).await;
    assert_eq!(answer, Err((Copy, link)));
    assert_eq!(remote.asked(), [Asked::CheckMachine]);

    // A plain file where the plugins' folder belongs.
    std::fs::remove_file(plugins.join("x")).unwrap();
    std::fs::remove_dir(&plugins).unwrap();
    std::fs::write(&plugins, "").unwrap();
    assert_eq!(
        install_stops(&check, Install, &bundles, &this()),
        [RemoteError::BadBundle {
            path: folder.clone(),
            reason: "plugins: is not a plain file or folder where one belongs".into(),
        }]
    );
    std::fs::remove_file(&plugins).unwrap();
    std::fs::create_dir(&plugins).unwrap();
    std::os::unix::fs::symlink("/path/to/elsewhere", plugins.join("x")).unwrap();

    // A folder that cannot be read: the system's words, and no path.
    std::fs::remove_file(plugins.join("x")).unwrap();
    std::fs::set_permissions(&plugins, std::fs::Permissions::from_mode(0o000)).unwrap();
    let readable = std::fs::read_dir(&plugins).is_ok();
    let stops = install_stops(&check, Install, &bundles, &this());
    std::fs::set_permissions(&plugins, std::fs::Permissions::from_mode(0o755)).unwrap();
    if readable {
        eprintln!("skipped: this user reads a folder of mode 000");
        return;
    }
    let [RemoteError::BadBundle { path, reason }] = &stops[..] else {
        panic!("{stops:?}");
    };
    assert_eq!(path, &folder);
    assert!(
        reason.starts_with("plugins: could not be read: Permission denied"),
        "{reason}"
    );
    assert!(!reason.contains('/'), "{reason}");
}

#[tokio::test]
async fn a_restart_stops_then_starts() {
    let (_scratch, no_bundle) = daemons(None);
    let remote = remote_with(machine_check(DaemonFound::Found(this()), Some(info(4242))));
    let (answer, events) = run(&*remote, Restart, &no_bundle).await;
    assert_eq!(answer, Ok(info(6161)));
    assert_eq!(
        steps(&events),
        [
            Running(Ssh),
            Done(Ssh, StepNote::None),
            Running(Check),
            Done(
                Check,
                StepNote::Machine(Box::new(machine_check(
                    DaemonFound::Found(this()),
                    Some(info(4242))
                )))
            ),
            Running(Start),
            Done(Start, StepNote::Started(info(6161))),
        ]
    );
    assert_eq!(
        remote.asked(),
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Stop,
            Asked::Start
        ]
    );

    // A daemon that does not stop is not started again.
    let remote = remote_with(machine_check(DaemonFound::Found(this()), Some(info(4242))));
    remote.answer_stops(vec![Err(RemoteError::DidNotStop)]);
    let (answer, events) = run(&*remote, Restart, &no_bundle).await;
    assert_eq!(answer, Err((Start, RemoteError::DidNotStop)));
    assert_told_in_order(&events, Restart);
    assert_eq!(
        remote.asked(),
        [Asked::CheckMachine, Asked::AskRunning, Asked::Stop]
    );
}

/// A daemon that runs there and answers that it is newer than this app is
/// never stopped, by any kind of run, whatever its program file there says
/// (missing, unusable, older or this app's): the run ends at the check,
/// right after the question, with nothing copied, stopped or started. A run
/// the owner said yes to after a second question (`Unanswered::Proceed`)
/// asks again, and refuses the same.
#[tokio::test]
async fn a_running_newer_daemon_is_never_stopped_whatever_its_file_says() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let refusal = RemoteError::Newer {
        running: newer(),
        needed: this(),
    };
    let cases = [
        (
            DaemonFound::Missing,
            [Install, Upgrade, Reinstall].as_slice(),
        ),
        (
            DaemonFound::Unusable,
            [Install, Upgrade, Reinstall].as_slice(),
        ),
        (DaemonFound::Found(older()), [Upgrade, Reinstall].as_slice()),
        (
            DaemonFound::Found(this()),
            [Install, Upgrade, Reinstall, Restart].as_slice(),
        ),
    ];
    for (daemon, kinds) in cases {
        for &kind in kinds {
            for unanswered in [Unanswered::Refuse, Unanswered::Proceed] {
                let what = format!("{daemon:?} {kind:?} {unanswered:?}");
                let remote = remote_with(machine_check(daemon.clone(), Some(info(4242))));
                remote.answer_running(vec![Ok(newer())]);
                let (answer, events) = run_with(&*remote, kind, &bundles, unanswered).await;
                assert_eq!(answer, Err((Check, refusal.clone())), "{what}");
                assert_eq!(events.last(), Some(&Failed(Check, refusal.clone())));
                assert_eq!(
                    remote.asked(),
                    [Asked::CheckMachine, Asked::AskRunning],
                    "{what}"
                );
                assert_told_in_order(&events, kind);
            }
        }
    }
}

/// This app's program file there, while an older program still runs: an
/// upgrade stops it and starts this app's ("Copy the daemon" says it was
/// there already), and an install refuses, saying it is older.
#[tokio::test]
async fn an_older_program_beside_this_apps_file_is_restarted_by_an_upgrade_and_refused_by_an_install(
) {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let check = machine_check(DaemonFound::Found(this()), Some(info(4242)));
    let remote = remote_with(check.clone());
    remote.answer_running(vec![Ok(older())]);
    let (answer, events) = run(&*remote, Upgrade, &bundles).await;
    assert_eq!(answer.unwrap().pid, 6161);
    assert_eq!(
        remote.asked(),
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Stop,
            Asked::Start
        ]
    );
    assert!(steps(&events).contains(&Done(Copy, StepNote::AlreadyInstalled)));
    assert_told_in_order(&events, Upgrade);

    let remote = remote_with(check);
    remote.answer_running(vec![Ok(older())]);
    let (answer, events) = run(&*remote, Install, &bundles).await;
    assert_eq!(
        answer,
        Err((
            Check,
            RemoteError::Older {
                running: older(),
                needed: this()
            }
        ))
    );
    assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::AskRunning]);
    assert_told_in_order(&events, Install);
}

/// An install where a daemon runs and its program file there is missing or
/// cannot be used stops at the check, whatever the daemon answered: an
/// install stops no daemon, `Unanswered::Proceed` or not. An older one is
/// said to be older.
#[tokio::test]
async fn an_install_never_stops_a_daemon_that_runs() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    for daemon in [DaemonFound::Missing, DaemonFound::Unusable] {
        for unanswered in [Unanswered::Refuse, Unanswered::Proceed] {
            for answer in [Ok(this()), Err(RemoteError::NotAnswering { in_a_row: 1 })] {
                let what = format!("{daemon:?} {unanswered:?} {answer:?}");
                let remote = remote_with(machine_check(daemon.clone(), Some(info(4242))));
                remote.answer_running(vec![answer.clone()]);
                let (ran, events) = run_with(&*remote, Install, &bundles, unanswered).await;
                assert_eq!(ran, Err((Check, RemoteError::RunsWithoutProgram)), "{what}");
                assert_eq!(
                    remote.asked(),
                    [Asked::CheckMachine, Asked::AskRunning],
                    "{what}"
                );
                assert_told_in_order(&events, Install);
            }
            let remote = remote_with(machine_check(daemon.clone(), Some(info(4242))));
            remote.answer_running(vec![Ok(older())]);
            let (ran, _) = run_with(&*remote, Install, &bundles, unanswered).await;
            assert_eq!(
                ran,
                Err((
                    Check,
                    RemoteError::Older {
                        running: older(),
                        needed: this()
                    }
                )),
                "{daemon:?} {unanswered:?}"
            );
            assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::AskRunning]);
        }
    }
}

/// Only a daemon that did not answer (`NotAnswering`) "did not answer":
/// any other failure of the question (SSH's own, the forward's, an answer
/// that could not be read, a relay that could not open on this computer)
/// ends the run at the check as itself, for every kind of run and whatever
/// the owner said to a second question, before anything is copied, stopped
/// or started.
#[tokio::test]
async fn a_question_that_failed_ends_the_run_as_that_failure() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let failures = [
        RemoteError::SshMissing,
        RemoteError::SshFailed {
            last_line: "dev@build.example: Permission denied (publickey).".into(),
        },
        RemoteError::SshTimedOut,
        RemoteError::ForwardFailed {
            last_line: "Host key verification failed.".into(),
        },
        RemoteError::BadAnswer("ssh -G printed no hostname".into()),
        RemoteError::NoLocalRelay,
    ];
    let cases = [
        (
            DaemonFound::Missing,
            [Install, Upgrade, Reinstall].as_slice(),
        ),
        (DaemonFound::Found(older()), [Upgrade, Reinstall].as_slice()),
        (
            DaemonFound::Found(this()),
            [Install, Upgrade, Reinstall, Restart].as_slice(),
        ),
    ];
    for failure in failures {
        for (daemon, kinds) in &cases {
            for &kind in *kinds {
                for unanswered in [Unanswered::Refuse, Unanswered::Proceed] {
                    let what = format!("{failure:?} {daemon:?} {kind:?} {unanswered:?}");
                    let remote = remote_with(machine_check(daemon.clone(), Some(info(4242))));
                    remote.answer_running(vec![Err(failure.clone())]);
                    let (answer, events) = run_with(&*remote, kind, &bundles, unanswered).await;
                    assert_eq!(answer, Err((Check, failure.clone())), "{what}");
                    assert_eq!(
                        events.last(),
                        Some(&Failed(Check, failure.clone())),
                        "{what}"
                    );
                    assert_eq!(
                        remote.asked(),
                        [Asked::CheckMachine, Asked::AskRunning],
                        "{what}"
                    );
                    assert_told_in_order(&events, kind);
                }
            }
        }
    }
}

/// A daemon that runs there and does not answer is never read as older or
/// as this app's: a run that would stop it (an activation, a restart) ends
/// at the check with `DidNotAnswer` before anything is copied or stopped,
/// and goes on only when the owner said yes to a question that said so
/// (`Unanswered::Proceed`). A run that stops nothing goes on either way.
#[tokio::test]
async fn a_daemon_that_does_not_answer_is_stopped_only_after_its_own_question() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let silent = || Err(RemoteError::NotAnswering { in_a_row: 1 });
    // Reinstall over a missing file, a daemon running and silent:
    let remote = remote_with(machine_check(DaemonFound::Missing, Some(info(4242))));
    remote.answer_running(vec![silent()]);
    let (ran, events) = run_with(&*remote, Reinstall, &bundles, Unanswered::Refuse).await;
    assert_eq!(ran, Err((Check, RemoteError::DidNotAnswer)));
    assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::AskRunning]);
    assert_told_in_order(&events, Reinstall);
    let remote = remote_with(machine_check(DaemonFound::Missing, Some(info(4242))));
    remote.answer_running(vec![silent()]);
    let (ran, _) = run_with(&*remote, Reinstall, &bundles, Unanswered::Proceed).await;
    assert_eq!(ran.unwrap().pid, 5151);
    assert_eq!(
        remote.asked(),
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Copy,
            Asked::Activate
        ]
    );

    // Every other run that activates: the same.
    for (kind, daemon) in [
        (Upgrade, DaemonFound::Missing),
        (Upgrade, DaemonFound::Unusable),
        (Upgrade, DaemonFound::Found(older())),
        (Reinstall, DaemonFound::Found(this())),
    ] {
        let remote = remote_with(machine_check(daemon.clone(), Some(info(4242))));
        remote.answer_running(vec![silent()]);
        let (ran, _) = run_with(&*remote, kind, &bundles, Unanswered::Refuse).await;
        assert_eq!(
            ran,
            Err((Check, RemoteError::DidNotAnswer)),
            "{kind:?} {daemon:?}"
        );
        assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::AskRunning]);
        let remote = remote_with(machine_check(daemon.clone(), Some(info(4242))));
        remote.answer_running(vec![silent()]);
        let (ran, _) = run_with(&*remote, kind, &bundles, Unanswered::Proceed).await;
        assert_eq!(ran, Ok(info(5151)), "{kind:?} {daemon:?}");
        assert_eq!(
            remote.asked(),
            [
                Asked::CheckMachine,
                Asked::AskRunning,
                Asked::Copy,
                Asked::Activate
            ],
            "{kind:?} {daemon:?}"
        );
    }

    // A Restart: Refuse ends at the check; Proceed asks Stop, Start.
    let restart = || remote_with(machine_check(DaemonFound::Found(this()), Some(info(4242))));
    let remote = restart();
    remote.answer_running(vec![silent()]);
    let (ran, events) = run_with(&*remote, Restart, &bundles, Unanswered::Refuse).await;
    assert_eq!(ran, Err((Check, RemoteError::DidNotAnswer)));
    assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::AskRunning]);
    assert_told_in_order(&events, Restart);
    let remote = restart();
    remote.answer_running(vec![silent()]);
    let (ran, _) = run_with(&*remote, Restart, &bundles, Unanswered::Proceed).await;
    assert_eq!(ran, Ok(info(6161)));
    assert_eq!(
        remote.asked(),
        [
            Asked::CheckMachine,
            Asked::AskRunning,
            Asked::Stop,
            Asked::Start
        ]
    );

    // An Upgrade or an Install whose file is this app's, its daemon
    // silent, stops nothing (a start only): it goes on with Refuse too.
    for kind in [Upgrade, Install] {
        let remote = restart();
        remote.answer_running(vec![silent()]);
        let (ran, _) = run_with(&*remote, kind, &bundles, Unanswered::Refuse).await;
        assert_eq!(ran, Ok(info(6161)), "{kind:?}");
        assert_eq!(
            remote.asked(),
            [Asked::CheckMachine, Asked::AskRunning, Asked::Start],
            "{kind:?}"
        );
    }
}

/// How often `events` tell that the daemon running there did not answer.
fn unanswered_told(events: &[InstallEvent]) -> usize {
    events
        .iter()
        .filter(|event| **event == InstallEvent::Unanswered)
        .count()
}

/// A daemon that runs there and did not answer, in a run that then goes on,
/// is told once (`InstallEvent::Unanswered`), right before the check is
/// done: an Install or an Upgrade with this app's file there, which stops
/// nothing, and any run the owner said yes to (`Unanswered::Proceed`). So a
/// run that ends well is never read as one whose daemon answered. It is
/// never told when the daemon answered, when nothing runs there, when the
/// question failed as another error, or when the run ends at the check.
#[tokio::test]
async fn a_run_that_goes_on_past_a_daemon_that_did_not_answer_says_so() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let silent = || Err(RemoteError::NotAnswering { in_a_row: 1 });

    // An Install with nothing to copy: every event, in order.
    let check = machine_check(DaemonFound::Found(this()), Some(info(4242)));
    let remote = remote_with(check.clone());
    remote.answer_running(vec![silent()]);
    let (ran, events) = run(&*remote, Install, &bundles).await;
    assert_eq!(ran, Ok(info(6161)));
    assert_eq!(
        events,
        [
            Running(Ssh),
            Done(Ssh, StepNote::None),
            Running(Check),
            InstallEvent::Unanswered,
            Done(Check, StepNote::Machine(Box::new(check))),
            Running(Copy),
            Done(Copy, StepNote::AlreadyInstalled),
            Running(Start),
            Done(Start, StepNote::Started(info(6161))),
        ]
    );
    assert_told_in_order(&events, Install);

    // Every other run that goes on past it: told once, in order.
    for (kind, daemon, unanswered) in [
        (Upgrade, DaemonFound::Found(this()), Unanswered::Refuse),
        (Install, DaemonFound::Found(this()), Unanswered::Proceed),
        (Upgrade, DaemonFound::Found(this()), Unanswered::Proceed),
        (Upgrade, DaemonFound::Missing, Unanswered::Proceed),
        (Upgrade, DaemonFound::Unusable, Unanswered::Proceed),
        (Upgrade, DaemonFound::Found(older()), Unanswered::Proceed),
        (Reinstall, DaemonFound::Missing, Unanswered::Proceed),
        (Reinstall, DaemonFound::Found(this()), Unanswered::Proceed),
        (Restart, DaemonFound::Found(this()), Unanswered::Proceed),
    ] {
        let what = format!("{kind:?} {daemon:?} {unanswered:?}");
        let remote = remote_with(machine_check(daemon, Some(info(4242))));
        remote.answer_running(vec![silent()]);
        let (ran, events) = run_with(&*remote, kind, &bundles, unanswered).await;
        assert!(ran.is_ok(), "{what}: {ran:?}");
        assert_eq!(unanswered_told(&events), 1, "{what}");
        assert_told_in_order(&events, kind);
    }

    // The run ends at the check: never told.
    for (kind, daemon, unanswered, ended) in [
        (
            Reinstall,
            DaemonFound::Missing,
            Unanswered::Refuse,
            RemoteError::DidNotAnswer,
        ),
        (
            Upgrade,
            DaemonFound::Found(older()),
            Unanswered::Refuse,
            RemoteError::DidNotAnswer,
        ),
        (
            Restart,
            DaemonFound::Found(this()),
            Unanswered::Refuse,
            RemoteError::DidNotAnswer,
        ),
        (
            Install,
            DaemonFound::Missing,
            Unanswered::Refuse,
            RemoteError::RunsWithoutProgram,
        ),
        (
            Install,
            DaemonFound::Unusable,
            Unanswered::Proceed,
            RemoteError::RunsWithoutProgram,
        ),
    ] {
        let what = format!("{kind:?} {daemon:?} {unanswered:?}");
        let remote = remote_with(machine_check(daemon, Some(info(4242))));
        remote.answer_running(vec![silent()]);
        let (ran, events) = run_with(&*remote, kind, &bundles, unanswered).await;
        assert_eq!(ran, Err((Check, ended.clone())), "{what}");
        assert_eq!(events.last(), Some(&Failed(Check, ended)), "{what}");
        assert_eq!(unanswered_told(&events), 0, "{what}");
        assert_told_in_order(&events, kind);
    }

    // It answered, whatever the run does next: never told.
    for (kind, daemon, answer) in [
        (Install, DaemonFound::Found(this()), this()),
        (Upgrade, DaemonFound::Found(this()), older()),
        (Upgrade, DaemonFound::Found(older()), older()),
        (Reinstall, DaemonFound::Missing, this()),
        (Restart, DaemonFound::Found(this()), this()),
        (Upgrade, DaemonFound::Found(this()), newer()),
    ] {
        let what = format!("{kind:?} {daemon:?} {answer:?}");
        let remote = remote_with(machine_check(daemon, Some(info(4242))));
        remote.answer_running(vec![Ok(answer)]);
        let (_, events) = run_with(&*remote, kind, &bundles, Unanswered::Proceed).await;
        assert_eq!(unanswered_told(&events), 0, "{what}");
        assert_told_in_order(&events, kind);
    }

    // Nothing runs there: nothing is asked, nothing told.
    for kind in [Install, Upgrade, Reinstall, Restart] {
        let remote = remote_with(machine_check(DaemonFound::Found(this()), None));
        let (ran, events) = run_with(&*remote, kind, &bundles, Unanswered::Proceed).await;
        assert!(ran.is_ok(), "{kind:?}: {ran:?}");
        assert_eq!(unanswered_told(&events), 0, "{kind:?}");
        assert!(!remote.asked().contains(&Asked::AskRunning), "{kind:?}");
        assert_told_in_order(&events, kind);
    }

    // The question failed as another error: the daemon was never asked, so
    // nothing is told of it.
    for failure in [RemoteError::SshTimedOut, RemoteError::NoLocalRelay] {
        for kind in [Install, Upgrade, Reinstall, Restart] {
            let what = format!("{failure:?} {kind:?}");
            let remote = remote_with(machine_check(DaemonFound::Found(this()), Some(info(4242))));
            remote.answer_running(vec![Err(failure.clone())]);
            let (ran, events) = run_with(&*remote, kind, &bundles, Unanswered::Proceed).await;
            assert_eq!(ran, Err((Check, failure.clone())), "{what}");
            assert_eq!(unanswered_told(&events), 0, "{what}");
            assert_told_in_order(&events, kind);
        }
    }
}

/// A run whose question said that nothing runs there (an upgrade or a
/// reinstall asked with Install's text, after a check that found no daemon)
/// stops at the check when a daemon runs there, for every kind, whatever
/// its program file and whatever it would answer: it is asked nothing, and
/// nothing is copied, stopped or started. Where nothing runs, the run is
/// the one it would have been.
#[tokio::test]
async fn a_run_asked_as_if_nothing_ran_there_stops_nothing_when_a_daemon_does() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    for kind in [Install, Upgrade, Reinstall, Restart] {
        for daemon in [
            DaemonFound::Missing,
            DaemonFound::Unusable,
            DaemonFound::Found(older()),
            DaemonFound::Found(this()),
        ] {
            for unanswered in [Unanswered::Refuse, Unanswered::Proceed] {
                for answer in [
                    Ok(this()),
                    Ok(older()),
                    Ok(newer()),
                    Err(RemoteError::NotAnswering { in_a_row: 1 }),
                ] {
                    let what = format!("{kind:?} {daemon:?} {unanswered:?} {answer:?}");
                    let remote = remote_with(machine_check(daemon.clone(), Some(info(4242))));
                    remote.answer_running(vec![answer]);
                    let (ran, events) =
                        run_asked(&*remote, kind, &bundles, asked(unanswered, true)).await;
                    assert_eq!(ran, Err((Check, RemoteError::RunsThere)), "{what}");
                    assert_eq!(
                        events.last(),
                        Some(&Failed(Check, RemoteError::RunsThere)),
                        "{what}"
                    );
                    assert_eq!(remote.asked(), [Asked::CheckMachine], "{what}");
                    assert_eq!(unanswered_told(&events), 0, "{what}");
                    assert_told_in_order(&events, kind);
                }
            }
        }
    }

    // Nothing runs there: the same run, events and calls as when the
    // question did not say so.
    for (kind, daemon) in [
        (Install, DaemonFound::Missing),
        (Upgrade, DaemonFound::Missing),
        (Upgrade, DaemonFound::Found(older())),
        (Reinstall, DaemonFound::Found(this())),
        (Restart, DaemonFound::Found(this())),
        (Restart, DaemonFound::Missing),
    ] {
        let what = format!("{kind:?} {daemon:?}");
        let said_nothing = remote_with(machine_check(daemon.clone(), None));
        let before = run_asked(
            &*said_nothing,
            kind,
            &bundles,
            asked(Unanswered::Refuse, false),
        )
        .await;
        let said_none = remote_with(machine_check(daemon.clone(), None));
        let after = run_asked(&*said_none, kind, &bundles, asked(Unanswered::Refuse, true)).await;
        assert_eq!(after, before, "{what}");
        assert_eq!(said_none.asked(), said_nothing.asked(), "{what}");
        assert!(!said_none.asked().contains(&Asked::AskRunning), "{what}");
        assert_told_in_order(&after.1, kind);
    }
}

/// The question is asked only of a daemon that runs, and only when the
/// check does not stop the run first.
#[tokio::test]
async fn nothing_is_asked_when_nothing_runs_or_the_check_stops_the_run() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let remote = remote_with(machine_check(DaemonFound::Missing, None));
    let (answer, _) = run(&*remote, Install, &bundles).await;
    assert_eq!(answer, Ok(info(5151)));
    assert_eq!(
        remote.asked(),
        [Asked::CheckMachine, Asked::Copy, Asked::Activate]
    );

    let remote = remote_with(machine_check(DaemonFound::Found(newer()), Some(info(4242))));
    let (answer, _) = run(&*remote, Upgrade, &bundles).await;
    assert_eq!(
        answer,
        Err((
            Check,
            RemoteError::Newer {
                running: newer(),
                needed: this()
            }
        ))
    );
    assert_eq!(remote.asked(), [Asked::CheckMachine]);

    let mut foreign = machine_check(DaemonFound::Found(this()), Some(info(4242)));
    foreign.machine.bin = Some(BinFolder::NotOurs);
    foreign.machine.bin_others = None;
    let remote = remote_with(foreign);
    let (answer, events) = run(&*remote, Reinstall, &bundles).await;
    assert_eq!(answer, Err((Copy, RemoteError::ForeignBin)));
    assert_eq!(remote.asked(), [Asked::CheckMachine]);
    assert_told_in_order(&events, Reinstall);
}

/// "Connect over SSH" is done as soon as the machine's first call answered,
/// while the rest of the check (the tools' call, a connection of its own)
/// still runs.
#[tokio::test]
async fn ssh_is_done_once_the_machine_answered() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let remote = remote_with(machine_check(DaemonFound::Missing, None));
    let release = remote.hold(Asked::CheckMachine);
    let events = Arc::new(Mutex::new(Vec::new()));
    let run = tokio::spawn({
        let (remote, events) = (Arc::clone(&remote), Arc::clone(&events));
        async move {
            run_install(
                &*remote,
                Install,
                &bundles,
                &this(),
                asked(Unanswered::Refuse, false),
                &|event| events.lock().unwrap().push(event),
            )
            .await
        }
    });
    let deadline = Instant::now() + PATIENCE;
    while !events.lock().unwrap().contains(&Running(Check)) {
        assert!(Instant::now() < deadline, "the check was never told");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(
        steps(&events.lock().unwrap()),
        [Running(Ssh), Done(Ssh, StepNote::None), Running(Check)]
    );
    assert_eq!(remote.asked(), [Asked::CheckMachine]);
    release();
    let ran = tokio::time::timeout(PATIENCE, run)
        .await
        .expect("the run did not end")
        .unwrap();
    assert!(ran.is_ok(), "{ran:?}");
    assert_told_in_order(&events.lock().unwrap(), Install);
}

/// Each step ends once, as done or failed; a failure ends the run: nothing
/// more is told, nothing more is asked of the remote.
#[tokio::test]
async fn a_failure_ends_the_run_at_its_step() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    for (error, step) in [
        (RemoteError::SshMissing, Ssh),
        (
            RemoteError::SshFailed {
                last_line: "dev@build.example: Permission denied (publickey).".into(),
            },
            Ssh,
        ),
        (RemoteError::SshTimedOut, Ssh),
        (RemoteError::NoCheck, Check),
        (
            RemoteError::BadAnswer("the check printed no os".into()),
            Check,
        ),
    ] {
        let remote = ScriptedRemote::new(scripted_config(None, None));
        remote.answer_machine_checks(vec![Err(error.clone())]);
        let (answer, events) = run(&*remote, Install, &bundles).await;
        assert_eq!(answer, Err((step, error.clone())));
        assert_eq!(events.last(), Some(&Failed(step, error.clone())));
        assert_told_in_order(&events, Install);
        assert_eq!(remote.asked(), [Asked::CheckMachine], "{error:?}");
    }

    // The activation fails: the copy was done, the start fails.
    let remote = remote_with(machine_check(DaemonFound::Missing, None));
    remote.answer_activates(vec![Err(RemoteError::DidNotStop)]);
    let (answer, events) = run(&*remote, Install, &bundles).await;
    assert_eq!(answer, Err((Start, RemoteError::DidNotStop)));
    assert_told_in_order(&events, Install);
    assert_eq!(
        remote.asked(),
        [Asked::CheckMachine, Asked::Copy, Asked::Activate]
    );

    // A start that fails where no copy was needed.
    let remote = remote_with(machine_check(DaemonFound::Found(this()), None));
    let failed = RemoteError::DidNotStart {
        exit: Some(1),
        log: vec!["boom".into()],
    };
    remote.answer_starts(vec![Err(failed.clone())]);
    let (answer, events) = run(&*remote, Install, &bundles).await;
    assert_eq!(answer, Err((Start, failed)));
    assert_told_in_order(&events, Install);
    assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::Start]);
}

/// The tools' call and the connection of its own keep their own failures in
/// the check: neither stops a run (the app tells them).
#[tokio::test]
async fn the_tools_and_a_connection_of_its_own_stop_nothing() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let mut check = machine_check(DaemonFound::Missing, None);
    check.tools = Err(RemoteError::SshTimedOut);
    check.own_connection = Err(RemoteError::SshFailed {
        last_line: "dev@build.example: Permission denied (publickey).".into(),
    });
    assert_eq!(install_stops(&check, Install, &bundles, &this()), NONE);
    let remote = remote_with(check);
    let (answer, events) = run(&*remote, Install, &bundles).await;
    assert_eq!(answer, Ok(info(5151)));
    assert_told_in_order(&events, Install);
    assert_eq!(
        remote.asked(),
        [Asked::CheckMachine, Asked::Copy, Asked::Activate]
    );
}

#[tokio::test]
async fn the_progress_ends_at_its_total() {
    let (_scratch, bundles) = daemons(Some(48_000_000));
    let total = tar_len(&the_bundle(&bundles));
    let remote = remote_with(machine_check(DaemonFound::Missing, None));
    let (_, events) = run(&*remote, Install, &bundles).await;
    // The scripted copy tells its progress in two halves.
    let progress: Vec<&InstallEvent> = events
        .iter()
        .filter(|event| matches!(event, Progress { .. }))
        .collect();
    assert_eq!(
        progress,
        [
            &Progress {
                done: total / 2,
                total
            },
            &Progress { done: total, total }
        ]
    );
    assert!(events.contains(&Done(Copy, StepNote::Copied { bytes: total })));
}

/// A copy that counts past its stream is caught by a `debug_assert!`, which
/// only a test build has: this type and its test are built only there.
#[cfg(debug_assertions)]
mod over_counting {
    use futures::future::BoxFuture;
    use smithagents_client::remote::{CheckReport, DaemonLog, Forward, RemoteConfig, Route};

    use super::*;

    /// A scripted remote whose copy counts one byte more than its stream,
    /// which no real copy does.
    struct OverCounting(Arc<ScriptedRemote>);

    impl Remote for OverCounting {
        fn config(&self) -> &RemoteConfig {
            self.0.config()
        }

        fn check(&self) -> BoxFuture<'_, Result<CheckReport, RemoteError>> {
            self.0.check()
        }

        fn start(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
            self.0.start()
        }

        fn route(&self) -> BoxFuture<'_, Result<Route, RemoteError>> {
            self.0.route()
        }

        fn forward(&self, remote_port: u16) -> BoxFuture<'_, Result<Forward, RemoteError>> {
            self.0.forward(remote_port)
        }

        fn copy<'a>(
            &'a self,
            bundle: &'a Bundle,
            _expected: &'a DaemonVersion,
            progress: &'a (dyn Fn(u64) + Send + Sync),
        ) -> BoxFuture<'a, Result<(), RemoteError>> {
            Box::pin(async move {
                progress(tar_len(bundle) + 1);
                Ok(())
            })
        }

        fn activate(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>> {
            self.0.activate()
        }

        fn stop(&self) -> BoxFuture<'_, Result<(), RemoteError>> {
            self.0.stop()
        }

        fn log(&self) -> BoxFuture<'_, Result<DaemonLog, RemoteError>> {
            self.0.log()
        }

        fn check_machine<'a>(
            &'a self,
            connected: &'a (dyn Fn() + Send + Sync),
        ) -> BoxFuture<'a, Result<MachineCheck, RemoteError>> {
            self.0.check_machine(connected)
        }

        fn ask_running<'a>(
            &'a self,
            info: &'a DaemonInfo,
        ) -> BoxFuture<'a, Result<DaemonVersion, RemoteError>> {
            self.0.ask_running(info)
        }
    }

    /// A copy that counts past its total fails a test build, rather than show
    /// a full bar while bytes still go.
    #[tokio::test]
    #[should_panic(expected = "the copy counted more than its stream")]
    async fn a_copy_that_counts_past_its_total_fails_a_test_build() {
        let (_scratch, bundles) = daemons(Some(48_000_000));
        let remote = OverCounting(remote_with(machine_check(DaemonFound::Missing, None)));
        let _ = run(&remote, Install, &bundles).await;
    }
}

#[tokio::test]
async fn an_install_over_ssh_works_end_to_end() {
    let fake = FakeRemote::without_daemon();
    let home = fake.daemon_home();
    let bundles = daemons_holding(&fake, fake.bundle_of_this_daemon());
    let remote = SshRemote::new(fake.config(https_on(0)));
    let (answer, events) = run(&remote, Install, &bundles).await;
    assert_told_in_order(&events, Install);
    match answer {
        Ok(info) => assert!(runs_the_daemon_of(info.pid, &home)),
        // Still starting when the activation stopped waiting for it: the
        // connect below finds it, as the link would.
        Err((Start, RemoteError::DidNotStart { exit: None, .. })) => {}
        Err(e) => panic!(
            "the install failed: {e:?}; daemon log:\n{}",
            fake.log(&home)
        ),
    }
    assert!(steps(&events)
        .iter()
        .any(|event| matches!(event, Done(Copy, StepNote::Copied { .. }))));
    assert_eq!(
        scripts_run(&fake.ssh().calls()),
        ["machine", "tools", "own connection", "copy", "activate"]
    );
    assert!(home.join("bin").join("smithagentsd").is_file());
    assert!(home.join("bin/plugins/fixture/lib.so").is_file());
    assert!(home.join("bin/plugins/fixture/plugin.toml").is_file());
    assert!(!home.join("bin.new").exists());

    // Plan 2's Connector then connects, over HTTPS.
    let mut connector =
        Connector::start(Arc::new(SshRemote::new(fake.config(https_on(0)))), this())
            .await
            .unwrap();
    let connected = connect_patiently(&mut connector, &fake).await;
    assert!(
        matches!(connected.path, PathInUse::Https { .. }),
        "{:?}",
        connected.path
    );
    let lock = read_lockfile(&home).unwrap().unwrap();
    assert!(runs_the_daemon_of(lock.pid, &home));
    connected.client.list_agents(true).await.unwrap();
}
