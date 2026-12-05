//! Checking a machine and starting its daemon over SSH: `SshRemote` against
//! `fake-ssh` and the real daemon put by hand on a fake remote (a scratch
//! folder), with fake-claude. The real `ssh` is never run, and nothing reads
//! this machine's SSH configuration, keys or agent.
//!
//! A start that answers while the daemon is still starting is asked again,
//! as the link asks again, for up to a minute: no assertion needs a daemon
//! to start fast. Nothing here prints a start's or a check's standard
//! output, which holds the daemon's token.
//!
//! The fake remote's `PATH` is the shared tools folder of the support
//! crate (git's stand-in alone), then `/usr/bin:/bin`, where this machine
//! has no `busctl` and no `systemd-run`. On a Linux machine with systemd where the
//! test user lingers, a start here would ask that machine's real `busctl` (a
//! read) through its real `timeout`, and its real `systemd-run --user` probe
//! would fail: `fake-ssh` clears the environment, so there is no
//! `XDG_RUNTIME_DIR` (nor `DBUS_SESSION_BUS_ADDRESS`) to reach the user's
//! own bus by. The start then goes on as before, which is harmless.
//!
//! The tools "Check the machine" looks for are the fake remote's stand-ins
//! in its `remote-bin`, first on its login shell's `PATH`, and git's in
//! the shared tools folder; a tool a test leaves out is looked up in
//! `/usr/bin` and `/bin` too, where the support crate makes sure no agent
//! program or `mise` is, and, but for git, where the daemon's finder looks
//! after that `PATH`: mise's shims and `.local/bin` under the fake remote's
//! `HOME`, and the two fixed folders, which `fake-ssh` gives as the fake
//! machine's (`FakeSsh::fixed_dir`), never this computer's. Each
//! `--version` there is bounded by this machine's own programs: the real
//! `perl` watch on macOS (no `timeout`), the real `timeout` on Linux, each
//! of which ends the tool's whole process group.

mod common;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use smithagents_client::remote::{
    quote, tar_len, DaemonFound, DaemonLog, Remote, RemoteError, Script, ShellWord, Ssh, SshRemote,
    Tool, FINDER_FIXED_DIRS, START_SCRIPT,
};
use smithagents_core::daemon::{read_lockfile, DaemonInfo, DaemonVersion};

use common::{https_on, pid_alive, shell_script, FakeRemote};

/// Bounds each wait: a hang is a failure, not a stuck run.
const PATIENCE: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(25);

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// `remote.start()`, asked again while it answers that no daemon started in
/// time with no exit code (one is still starting: the next start finds
/// it), for up to a minute. The last answer.
async fn start_answer(remote: &SshRemote) -> Result<DaemonInfo, RemoteError> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        match remote.start().await {
            Err(RemoteError::DidNotStart { exit: None, .. }) if Instant::now() < deadline => {}
            answer => return answer,
        }
    }
}

/// [`start_answer`], which must be a started daemon.
async fn start_patiently(remote: &SshRemote, fake: &FakeRemote, home: &Path) -> DaemonInfo {
    match start_answer(remote).await {
        Ok(info) => info,
        Err(e) => panic!("the start failed: {e:?}; daemon log:\n{}", fake.log(home)),
    }
}

/// The lockfile of `home`, once it names a live process (60 s at most).
async fn wait_for_lockfile(fake: &FakeRemote, home: &Path) -> DaemonInfo {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Ok(Some(info)) = read_lockfile(home) {
            if pid_alive(info.pid) {
                return info;
            }
        }
        assert!(
            Instant::now() < deadline,
            "no daemon wrote its lockfile; daemon log:\n{}",
            fake.log(home)
        );
        tokio::time::sleep(POLL).await;
    }
}

/// Every file whose name starts with `pwned` under `dir`.
fn pwned_files(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            found.extend(pwned_files(&path));
        } else if entry.file_name().to_string_lossy().starts_with("pwned") {
            found.push(path.display().to_string());
        }
    }
    found
}

#[tokio::test]
async fn a_machine_without_the_daemon_says_so() {
    let fake = FakeRemote::without_daemon();
    let remote = SshRemote::new(fake.config(None));
    let r = remote.check().await.unwrap();
    assert_eq!((r.daemon, r.running), (DaemonFound::Missing, None));
    assert_eq!(
        r.home,
        format!("{}/.smithagents", fake.remote_home().display())
    );
    assert_eq!(r.user_home.as_deref(), Some(text(fake.remote_home())));
    // `uname`'s names, as Rust names this machine.
    assert_eq!(
        (r.os.as_str(), r.arch.as_str()),
        (std::env::consts::OS, std::env::consts::ARCH)
    );
    // One call, with the home as typed, in quotes, for the remote to expand.
    let calls = fake.ssh().calls();
    assert_eq!(calls.len(), 1);
    let command = calls[0].last().unwrap();
    assert!(
        command.starts_with("sh -s -- ") && command.ends_with(" '~/.smithagents'"),
        "{command}"
    );
    assert_eq!(remote.config().destination.as_str(), "dev@build.example");
}

#[tokio::test]
async fn the_daemon_put_by_hand_is_found_started_and_found_running() {
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let remote = SshRemote::new(fake.config(https_on(0)));
    let first = remote.check().await.unwrap();
    assert_eq!(
        first.daemon,
        DaemonFound::Found(DaemonVersion::this_build())
    );
    assert_eq!(first.running, None);

    let info = start_patiently(&remote, &fake, &home).await;
    assert!(info.tls.as_ref().is_some_and(|tls| tls.port != 0));
    assert!(pid_alive(info.pid));
    assert_eq!(read_lockfile(&home).unwrap(), Some(info.clone()));
    // The daemon's own arguments, each as one.
    assert_eq!(
        fake.started_args(&home),
        [
            "--home",
            text(&home),
            "--no-idle-exit",
            "--listen",
            "127.0.0.1:0"
        ]
    );

    let again = remote.check().await.unwrap();
    assert_eq!(again.running.as_ref().map(|i| i.pid), Some(info.pid));
    assert_eq!(again.running.as_ref(), Some(&info));
    // The lockfile's line, with the token and the fingerprint, is in no
    // Debug text and not in the daemon's log.
    let token = info.token.expose();
    let fingerprint = info.tls.as_ref().unwrap().fingerprint.as_str();
    let digits = &fingerprint["sha256:".len()..];
    for shown in [format!("{again:?}"), format!("{again:#?}"), fake.log(&home)] {
        assert!(!shown.contains(token), "the token is shown");
        assert!(!shown.contains(digits), "the fingerprint is shown");
    }

    // Its log grew past 10 MiB. A second start finds the first: it launches
    // nothing and moves no log.
    let launched = fake.launches(&home);
    let log = home.join("run").join("daemon.log");
    let over = std::fs::metadata(&log).unwrap().len().max(10 * 1024 * 1024) + 1;
    File::options()
        .write(true)
        .open(&log)
        .unwrap()
        .set_len(over)
        .unwrap();
    assert_eq!(
        remote.start().await.unwrap(),
        info,
        "a second start finds the first"
    );
    assert_eq!(fake.launches(&home), launched);
    assert!(!home.join("run").join("daemon.log.1").exists());
    // Still the one daemon.
    assert_eq!(read_lockfile(&home).unwrap(), Some(info.clone()));
    assert!(pid_alive(info.pid));
}

/// Without systemd (this machine's case, and the fake remote's), the daemon
/// is started inside the session as before: the start answers its
/// lockfile, and the daemon gets the arguments it always did.
#[tokio::test]
async fn a_machine_without_systemd_starts_the_daemon_as_before() {
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let remote = SshRemote::new(fake.config(https_on(0)));
    let info = start_patiently(&remote, &fake, &home).await;
    assert_eq!(read_lockfile(&home).unwrap(), Some(info.clone()));
    assert!(common::runs_the_daemon_of(info.pid, &home));
    assert_eq!(
        fake.started_args(&home),
        [
            "--home",
            text(&home),
            "--no-idle-exit",
            "--listen",
            "127.0.0.1:0"
        ]
    );
}

#[tokio::test]
async fn start_lets_ssh_return_while_the_daemon_runs() {
    // A real sshd keeps a session open while anything holds its output: run
    // the start as the runner does, and wait as sshd would, for ssh to exit
    // AND for its standard output and error to close.
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let config = fake.config(https_on(0));
    let command = format!(
        "sh -s -- {} {} {}",
        quote("test-nonce").unwrap(),
        quote("~/.smithagents").unwrap(),
        quote("127.0.0.1:0").unwrap()
    );
    let args = Ssh::new(&config).args(&command);
    let program = config.ssh_program.clone();
    let (sent, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Write;
        let out = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .and_then(|mut child| {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(START_SCRIPT.as_str().as_bytes());
                }
                child.wait_with_output()
            });
        let _ = sent.send(out);
    });
    // Within the start's own 10 s for the lockfile, unless a daemon holds
    // the session's output.
    let out = ended
        .recv_timeout(PATIENCE)
        .unwrap_or_else(|_| {
            panic!(
                "the start's session did not end; daemon log:\n{}",
                fake.log(&home)
            )
        })
        .unwrap();
    assert!(out.status.success(), "{:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("started=1")
            || stdout.contains("started=0")
            || stdout.contains("\"started\":true")
            || stdout.contains("\"started\":false"),
        "{stdout}"
    );
    // And the daemon keeps running.
    let info = wait_for_lockfile(&fake, &home).await;
    let again = SshRemote::new(config).check().await.unwrap();
    assert_eq!(again.running.map(|i| i.pid), Some(info.pid));
}

/// A `sleep 30` this test started, and a lockfile in `home` naming it.
/// Dropped, the lockfile goes first, so no fixture signals that pid once the
/// sleep is gone; then the sleep is killed and reaped.
struct Planted {
    sleep: Child,
    lockfile: PathBuf,
}

impl Planted {
    fn new(home: &Path) -> Self {
        let sleep = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let lockfile = home.join("run").join("daemon.json");
        std::fs::create_dir_all(lockfile.parent().unwrap()).unwrap();
        std::fs::write(
            &lockfile,
            format!(
                "{{\"pid\":{},\"port\":1,\"token\":\"t\",\"version\":\"0.1.0\"}}",
                sleep.id()
            ),
        )
        .unwrap();
        Self { sleep, lockfile }
    }

    fn alive(&mut self) -> bool {
        self.sleep.try_wait().unwrap().is_none()
    }
}

impl Drop for Planted {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.lockfile);
        let _ = self.sleep.kill();
        let _ = self.sleep.wait();
    }
}

#[tokio::test]
async fn a_pid_of_another_program_is_not_the_daemon() {
    let fake = FakeRemote::new();
    // Dropped before `fake`.
    let mut planted = Planted::new(&fake.daemon_home());
    let remote = SshRemote::new(fake.config(None));
    let r = remote.check().await.unwrap();
    assert_eq!(r.daemon, DaemonFound::Found(DaemonVersion::this_build()));
    assert_eq!(r.running, None);
    // The check signals nothing: the sleep is still there.
    assert!(planted.alive());
}

#[tokio::test]
async fn the_fixtures_never_signal_a_pid_that_is_not_their_daemon() {
    // A lockfile left by a daemon that crashed, its pid now another
    // program's.
    let fake = FakeRemote::new();
    let mut planted = Planted::new(&fake.daemon_home());
    assert!(!common::runs_the_daemon_of(
        planted.sleep.id(),
        &fake.daemon_home()
    ));
    common::stop_daemon(&fake.daemon_home());
    assert!(planted.alive(), "the sleep was signalled");
}

#[tokio::test]
async fn a_folder_that_cannot_be_made_is_an_end_with_its_reason() {
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    // `run` is a file: waiting would not change it.
    std::fs::write(home.join("run"), "").unwrap();
    let remote = SshRemote::new(fake.config(None));
    let RemoteError::DidNotStart { exit, log } = remote.start().await.unwrap_err() else {
        panic!("not DidNotStart")
    };
    assert!(exit.is_some_and(|code| code != 0), "{exit:?}");
    let last = log.last().unwrap();
    assert!(last.starts_with("mkdir:"), "{last}");
    assert_eq!(fake.launches(&home), 0);
    // The remote's drop reads `run/daemon.log`, and fails on one it cannot read.
    std::fs::remove_file(home.join("run")).unwrap();
}

#[tokio::test]
async fn a_busy_https_port_is_port_in_use() {
    let fake = FakeRemote::new();
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = busy.local_addr().unwrap().port();
    let remote = SshRemote::new(fake.config(https_on(port)));
    assert_eq!(
        start_answer(&remote).await.unwrap_err(),
        RemoteError::PortInUse { port }
    );
    assert_eq!(read_lockfile(&fake.daemon_home()).unwrap(), None);
    drop(busy);
}

#[tokio::test]
async fn any_other_failure_to_listen_is_did_not_start() {
    let fake = FakeRemote::without_daemon();
    let home = fake.daemon_home();
    // What the daemon prints when the address is not this machine's. The
    // port is only a value here: nothing binds it.
    let line = "smithagentsd: could not listen on 127.0.0.1:7443: \
                Cannot assign requested address (os error 49)";
    fake.install_program(&home, &format!("echo \"{line}\" >&2\nexit 4"));
    let remote = SshRemote::new(fake.config(https_on(7443)));
    let RemoteError::DidNotStart { exit, log } = start_answer(&remote).await.unwrap_err() else {
        panic!("not DidNotStart")
    };
    assert_eq!(exit, Some(4));
    assert_eq!(log.last().map(String::as_str), Some(line));
}

#[tokio::test]
async fn a_daemon_that_cannot_start_says_how_it_ended() {
    let fake = FakeRemote::without_daemon();
    let home = fake.daemon_home();
    fake.install_program(&home, "echo boom\nexit 7");
    let remote = SshRemote::new(fake.config(https_on(0)));
    let RemoteError::DidNotStart { exit, log } = start_answer(&remote).await.unwrap_err() else {
        panic!("not DidNotStart")
    };
    assert_eq!(exit, Some(7));
    assert_eq!(log.last().map(String::as_str), Some("boom"));
}

#[tokio::test]
async fn a_log_over_ten_mebibytes_is_moved_aside() {
    use std::os::unix::fs::PermissionsExt;

    let fake = FakeRemote::without_daemon();
    let home = fake.daemon_home();
    fake.install_program(&home, "echo boom\nexit 7");
    let run = home.join("run");
    std::fs::create_dir_all(&run).unwrap();
    let made = std::fs::metadata(&run).unwrap().permissions().mode();
    let (log, moved) = (run.join("daemon.log"), run.join("daemon.log.1"));
    let len = |path: &Path| std::fs::metadata(path).unwrap().len();
    // Exactly 10 MiB (a file with nothing written in it) stays.
    File::create(&log)
        .unwrap()
        .set_len(10 * 1024 * 1024)
        .unwrap();
    let remote = SshRemote::new(fake.config(None));
    let RemoteError::DidNotStart { log: lines, .. } = start_answer(&remote).await.unwrap_err()
    else {
        panic!("not DidNotStart")
    };
    assert_eq!(lines.last().map(String::as_str), Some("boom"));
    assert!(!moved.exists());
    let grown = len(&log);
    assert!(grown > 10 * 1024 * 1024);
    // A `run` the start did not make keeps its mode (the scripts' tests
    // show one it makes is 0700).
    let mode = std::fs::metadata(&run).unwrap().permissions().mode();
    assert_eq!(mode, made);

    // Over it, it is moved aside before the daemon starts.
    let RemoteError::DidNotStart { log: lines, .. } = start_answer(&remote).await.unwrap_err()
    else {
        panic!("not DidNotStart")
    };
    assert_eq!(lines.last().map(String::as_str), Some("boom"));
    assert_eq!(len(&moved), grown);
    assert!(len(&log) < 1024, "{}", len(&log));
}

#[tokio::test]
async fn a_home_with_shell_characters_is_one_literal_folder() {
    let fake = FakeRemote::without_daemon();
    let remote_home = text(fake.remote_home()).to_owned();
    let absolute = format!("{remote_home}/abs $(touch pwned4) dir");
    for typed in [
        "~/sa $(touch pwned) `touch pwned2`",
        "~/a b/$HOME/*",
        "~/-x $(touch pwned3)",
        "~/d\u{e9} j\u{e0}/\u{65e5}\u{672c} \"q\" %s %n=x;y|z&w",
        &absolute,
    ] {
        let expected = match typed.strip_prefix("~/") {
            Some(rest) => format!("{remote_home}/{rest}"),
            None => typed.to_owned(),
        };
        let r = SshRemote::new(fake.config_for(typed, None))
            .check()
            .await
            .unwrap();
        assert_eq!(r.home, expected, "{typed}");
        assert_eq!(
            (r.daemon, r.running),
            (DaemonFound::Missing, None),
            "{typed}"
        );
    }

    // The daemon is found, started and found running in such a home: each
    // script and the daemon get it as one argument.
    let typed = "~/-sa $(touch pwned) `touch pwned2` $HOME * d\u{e9}";
    let home = PathBuf::from(format!("{remote_home}/{}", &typed[2..]));
    fake.install_daemon(&home);
    let remote = SshRemote::new(fake.config_for(typed, https_on(0)));
    assert_eq!(
        remote.check().await.unwrap().daemon,
        DaemonFound::Found(DaemonVersion::this_build())
    );
    let info = start_patiently(&remote, &fake, &home).await;
    assert_eq!(read_lockfile(&home).unwrap(), Some(info.clone()));
    assert_eq!(
        fake.started_args(&home),
        [
            "--home",
            text(&home),
            "--no-idle-exit",
            "--listen",
            "127.0.0.1:0"
        ]
    );
    assert_eq!(
        remote.check().await.unwrap().running.map(|i| i.pid),
        Some(info.pid)
    );
    assert_eq!(pwned_files(fake.scratch()), Vec::<String>::new());
}

#[tokio::test]
async fn the_daemon_gets_the_login_shells_path_and_none_of_its_noise() {
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    // A login shell whose profile prints, before what it runs, and sets PATH.
    let shell = shell_script(
        &fake.scratch().join("profile-sh"),
        "echo \"Welcome to the box\"\n\
         echo \"smithagents_path=/not/this/one\"\n\
         echo \"profile noise\" >&2\n\
         if [ \"$1\" = -lc ]; then shift; PATH=/path/to/profile/bin:/usr/bin:/bin; export PATH; \
         exec /bin/sh -c \"$@\"; fi\n\
         exec /bin/sh \"$@\"",
    );
    fake.ssh().login_shell(&shell);
    let remote = SshRemote::new(fake.config(https_on(0)));
    let info = start_patiently(&remote, &fake, &home).await;
    assert_eq!(
        fake.started_path(&home),
        "/path/to/profile/bin:/usr/bin:/bin"
    );
    let log = fake.log(&home);
    assert!(
        !log.contains("Welcome") && !log.contains("profile noise") && !log.contains("/not/this"),
        "{log}"
    );
    assert!(pid_alive(info.pid));
}

#[tokio::test]
async fn a_login_shell_that_fails_leaves_the_scripts_own_path() {
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let shell = shell_script(
        &fake.scratch().join("failing-sh"),
        "case \"$1\" in\n\
         -l|-lc) echo \"the profile cannot be read\" >&2; exit 1 ;;\n\
         *) exec /bin/sh \"$@\" ;;\n\
         esac",
    );
    fake.ssh().login_shell(&shell);
    // Without HTTPS, too: no --listen.
    let remote = SshRemote::new(fake.config(None));
    let info = start_patiently(&remote, &fake, &home).await;
    assert_eq!(fake.started_path(&home), fake.command_path());
    assert_eq!(
        fake.started_args(&home),
        ["--home", text(&home), "--no-idle-exit"]
    );
    assert_eq!(info.tls, None);
}

// ---- Copy, activate, stop and the log ---------------------------------------

/// The mode bits of `path`.
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

/// `remote.activate()`, and, when it answers that the daemon it started is
/// still starting, the start asked again until it is found (as the link
/// asks), for up to a minute.
async fn activate_patiently(remote: &SshRemote, fake: &FakeRemote, home: &Path) -> DaemonInfo {
    match remote.activate().await {
        Ok(info) => info,
        Err(RemoteError::DidNotStart { exit: None, .. }) => {
            start_patiently(remote, fake, home).await
        }
        Err(e) => panic!(
            "the activation failed: {e:?}; daemon log:\n{}",
            fake.log(home)
        ),
    }
}

#[tokio::test]
async fn a_bundle_is_copied_checked_and_activated() {
    let fake = FakeRemote::without_daemon();
    let home = fake.daemon_home();
    let remote = SshRemote::new(fake.config(https_on(0)));
    let bundle = fake.bundle_of_this_daemon();
    let progress = Mutex::new(Vec::new());
    remote
        .copy(&bundle, &DaemonVersion::this_build(), &|n| {
            progress.lock().unwrap().push(n)
        })
        .await
        .unwrap();
    let reported = progress.into_inner().unwrap();
    assert_eq!(*reported.last().unwrap(), tar_len(&bundle));
    assert!(reported.windows(2).all(|w| w[0] < w[1]), "{reported:?}");
    // The copy is unpacked in bin.new, with the modes the stream gives.
    let new = home.join("bin.new");
    assert_eq!(mode(&new), 0o700);
    assert_eq!(mode(&new.join("smithagentsd")), 0o700);
    assert_eq!(mode(&new.join("plugins")), 0o700);
    assert_eq!(mode(&new.join("plugins/fixture")), 0o700);
    assert_eq!(mode(&new.join("plugins/fixture/lib.so")), 0o700);
    assert_eq!(mode(&new.join("plugins/fixture/plugin.toml")), 0o600);
    assert_eq!(
        std::fs::read(new.join("smithagentsd")).unwrap(),
        std::fs::read(bundle.folder.join("smithagentsd")).unwrap()
    );
    // The home was made for it, the daemon's alone.
    assert_eq!(mode(&home), 0o700);
    assert!(!home.join("bin").exists());
    // One call, compressed, with the home, the line this app needs, the
    // number of entries and the mount table to read.
    let calls = fake.ssh().calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].windows(2).any(|w| w == ["-o", "Compression=yes"]));
    let line = DaemonVersion::this_build().line();
    let entries = bundle.files.len();
    assert!(
        calls[0].last().unwrap().ends_with(&format!(
            "' '~/.smithagents' '{line}' '{entries}' '/proc/self/mountinfo'"
        )),
        "{:?}",
        calls[0].last()
    );

    let info = activate_patiently(&remote, &fake, &home).await;
    assert!(home.join("bin").join("smithagentsd").is_file());
    assert!(home.join("bin/plugins/fixture/lib.so").is_file());
    assert!(!new.exists());
    assert!(!home.join("bin.old").exists());
    assert!(pid_alive(info.pid));
    assert!(common::runs_the_daemon_of(info.pid, &home));
    assert_eq!(read_lockfile(&home).unwrap(), Some(info.clone()));
    let r = remote.check().await.unwrap();
    assert_eq!(r.daemon, DaemonFound::Found(DaemonVersion::this_build()));
    assert_eq!(r.running, Some(info));
    assert_eq!(
        fake.started_args(&home),
        [
            "--home",
            text(&home),
            "--no-idle-exit",
            "--listen",
            "127.0.0.1:0"
        ]
    );
}

#[tokio::test]
async fn a_wrong_bundle_is_removed_there_and_the_running_daemon_is_untouched() {
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let remote = SshRemote::new(fake.config(None));
    let info = start_patiently(&remote, &fake, &home).await;
    let program = home.join("bin").join("smithagentsd");
    let before = std::fs::read(&program).unwrap();
    for (line, got) in [
        (
            "smithagentsd 0.1.0 protocol 99",
            Some("smithagentsd 0.1.0 protocol 99"),
        ),
        // Nothing printed: not a program that machine can run.
        ("", None),
    ] {
        let other = fake.bundle_script(line);
        let err = remote
            .copy(&other, &DaemonVersion::this_build(), &|_| {})
            .await
            .unwrap_err();
        assert_eq!(
            err,
            RemoteError::WrongBundle {
                folder: other.folder.clone(),
                got: got.map(str::to_owned),
                needed: DaemonVersion::this_build()
            },
            "{line:?}"
        );
        assert!(!home.join("bin.new").exists(), "{line:?}");
        assert_eq!(std::fs::read(&program).unwrap(), before, "{line:?}");
        assert!(pid_alive(info.pid), "{line:?}");
        assert_eq!(
            read_lockfile(&home).unwrap(),
            Some(info.clone()),
            "{line:?}"
        );
    }
}

/// A copy cut short on this side never reaches activate: a file of the
/// bundle that changed after it was read (its second file, after the
/// daemon's and `plugins/`) fails the copy, whatever the other machine
/// answers. The call is killed; what was unpacked so far is in `bin.part`,
/// never in `bin.new` (the next copy removes both first); the running
/// daemon and `bin` are untouched.
#[tokio::test]
async fn a_bundle_that_changes_while_it_is_sent_fails_the_copy() {
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let remote = SshRemote::new(fake.config(None));
    let info = start_patiently(&remote, &fake, &home).await;
    let program = home.join("bin").join("smithagentsd");
    let before = std::fs::read(&program).unwrap();
    let bundle = fake.bundle_with_file(4 * 1024 * 1024);
    // Longer now than when the bundle was read.
    std::fs::File::options()
        .append(true)
        .open(bundle.folder.join("plugins/big.bin"))
        .unwrap()
        .set_len(5 * 1024 * 1024)
        .unwrap();
    let err = remote
        .copy(&bundle, &DaemonVersion::this_build(), &|_| {})
        .await
        .unwrap_err();
    assert_eq!(
        err,
        RemoteError::CopyFailed {
            last_line: "what was sent could not be read: plugins/big.bin: changed after the \
                        bundle was read"
                .into()
        }
    );
    assert!(!home.join("bin.new").exists());
    assert_eq!(std::fs::read(&program).unwrap(), before);
    assert!(pid_alive(info.pid));
    assert_eq!(read_lockfile(&home).unwrap(), Some(info.clone()));

    // The next copy removes what was left (folders that are SmithAgents'
    // own, as a copy cut short leaves them), and copies.
    let whole = fake.bundle_of_this_daemon();
    for left in ["bin.new/plugins/left", "bin.part/plugins/left"] {
        std::fs::create_dir_all(home.join(left)).unwrap();
    }
    remote
        .copy(&whole, &DaemonVersion::this_build(), &|_| {})
        .await
        .unwrap();
    assert!(!home.join("bin.new/plugins/left").exists() && !home.join("bin.part").exists());
    assert!(!home.join("bin.new/plugins/big.bin").exists());
    assert!(home.join("bin.new/plugins/fixture/plugin.toml").exists());
    assert!(pid_alive(info.pid));
}

#[tokio::test]
async fn stop_signals_only_the_daemon() {
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let remote = SshRemote::new(fake.config(None));
    {
        // Dropped before `fake`.
        let mut planted = Planted::new(&home);
        remote.stop().await.unwrap();
        assert!(planted.alive(), "the sleep was signalled");
    }
    let info = start_patiently(&remote, &fake, &home).await;
    let began = Instant::now();
    remote.stop().await.unwrap();
    // Within the stop's 35 s.
    assert!(began.elapsed() < Duration::from_secs(35));
    assert!(!pid_alive(info.pid));
    assert_eq!(read_lockfile(&home).unwrap(), None);
    // Nothing runs now: a stop says so as well.
    remote.stop().await.unwrap();
}

#[tokio::test]
async fn activate_without_a_copy_stops_nothing() {
    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let remote = SshRemote::new(fake.config(None));
    let info = start_patiently(&remote, &fake, &home).await;
    assert_eq!(
        remote.activate().await.unwrap_err(),
        RemoteError::CopyFailed {
            last_line: "nothing was copied there".into()
        }
    );
    assert!(pid_alive(info.pid));
    assert_eq!(read_lockfile(&home).unwrap(), Some(info));
}

#[tokio::test]
async fn the_log_is_the_end_of_run_daemon_log() {
    let fake = FakeRemote::without_daemon();
    let home = fake.daemon_home();
    let remote = SshRemote::new(fake.config(None));
    // No log at all.
    assert_eq!(
        remote.log().await.unwrap(),
        DaemonLog {
            lines: Vec::new(),
            bytes: Some(0)
        }
    );
    let run = home.join("run");
    std::fs::create_dir_all(&run).unwrap();
    let text: String = (1..=250).map(|n| format!("line {n}\n")).collect();
    std::fs::write(run.join("daemon.log"), &text).unwrap();
    std::fs::write(run.join("daemon.log.1"), "old\n").unwrap();
    let log = remote.log().await.unwrap();
    let expected: Vec<String> = (51..=250).map(|n| format!("line {n}")).collect();
    assert_eq!(log.lines, expected);
    assert_eq!(log.bytes, Some(text.len() as u64));
    assert!(!log.lines.iter().any(|line| line.contains("old")));
}

#[tokio::test]
async fn a_token_in_the_log_is_never_shown() {
    let fake = FakeRemote::without_daemon();
    let run = fake.daemon_home().join("run");
    std::fs::create_dir_all(&run).unwrap();
    let token = "0123456789abcdef".repeat(4);
    let fingerprint = "ABCDEF0123456789".repeat(4);
    let commit = "a".repeat(40);
    std::fs::write(
        run.join("daemon.log"),
        format!(
            "starting\ntoken={token}\nthe certificate is sha256:{fingerprint} today\n\
             built from {commit}\n"
        ),
    )
    .unwrap();
    let log = SshRemote::new(fake.config(None)).log().await.unwrap();
    assert_eq!(
        log.lines,
        [
            "starting".to_owned(),
            "token=[hidden]".to_owned(),
            "the certificate is sha256:[hidden] today".to_owned(),
            format!("built from {commit}"),
        ]
    );
    let shown = format!("{log:?}");
    assert!(!shown.contains(&token) && !shown.contains(&fingerprint));
}

// ---- Check the machine --------------------------------------------------------

/// Every file and folder under `dir`, `dir` itself left out, with its size,
/// mode and modification time, in order.
fn tree(dir: &Path) -> Vec<(PathBuf, u64, u32, std::time::SystemTime)> {
    use std::os::unix::fs::MetadataExt;

    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    let mut found = Vec::new();
    for path in paths {
        let meta = std::fs::symlink_metadata(&path).unwrap();
        let is_dir = meta.is_dir();
        found.push((
            path.clone(),
            meta.len(),
            meta.mode(),
            meta.modified().unwrap(),
        ));
        if is_dir {
            found.extend(tree(&path));
        }
    }
    found
}

/// The line each tool's stand-in in `remote-bin` says for `--version`.
fn stand_in_line(tool: Tool) -> &'static str {
    match tool {
        Tool::Git => "git version 2.43.0",
        Tool::Mise => "2026.10.19 macos-arm64 (2026-10-19)",
        Tool::ClaudeCode => "2.1.332 (Claude Code)",
        Tool::Agy => "1.5.18",
        Tool::Codex => "codex-cli 0.151.0",
    }
}

#[tokio::test]
async fn the_machine_check_changes_nothing_there() {
    let fake = FakeRemote::new();
    fake.with_tools(&Tool::ALL);
    let before = tree(fake.remote_home());
    let check = SshRemote::new(fake.config(None))
        .check_machine(&|| {})
        .await
        .unwrap();
    assert_eq!(tree(fake.remote_home()), before);
    assert_eq!(
        check.check.daemon,
        DaemonFound::Found(DaemonVersion::this_build())
    );
    assert_eq!(check.check.running, None);
    let machine = &check.machine;
    assert!(machine.tar && machine.home_exists);
    assert_eq!(machine.writable, Some(true));
    assert!(machine.free_bytes.is_some_and(|free| free > 0));
    let tools = check.tools.as_ref().unwrap();
    for tool in Tool::ALL {
        let found = tools.get(tool).unwrap_or_else(|| panic!("no {tool:?}"));
        assert!(
            Path::new(&found.path).starts_with(fake.remote_bin()),
            "{tool:?}"
        );
        assert_eq!(
            found.version_line.as_deref(),
            Some(stand_in_line(tool)),
            "{tool:?}"
        );
    }
    assert_eq!(check.own_connection, Ok(()));
    assert_eq!(fake.ssh().calls().len(), 3);
}

/// A check through a fake remote a test gave no tools finds git's
/// stand-in, before the system folders on its login `PATH`: never this
/// machine's own git there (on a Mac without the command line tools,
/// running that opens a dialog).
#[tokio::test]
async fn a_fake_remote_has_gits_stand_in_from_the_start() {
    let fake = FakeRemote::new();
    let check = SshRemote::new(fake.config(None))
        .check_machine(&|| {})
        .await
        .unwrap();
    let tools = check.tools.unwrap();
    let git = tools.get(Tool::Git).unwrap();
    for system in ["/usr/bin/", "/bin/"] {
        assert!(!git.path.starts_with(system), "{git:?}");
    }
    assert_eq!(git.version_line.as_deref(), Some(stand_in_line(Tool::Git)));
}

/// A login shell that prints no `PATH` leaves the tools' check the
/// script's own: under `fake-ssh` that has git's stand-in before the system
/// folders too, so this machine's own git is not run that way either.
#[tokio::test]
async fn a_login_shell_that_prints_nothing_never_reaches_this_machines_git() {
    let fake = FakeRemote::new();
    let silent = shell_script(
        &fake.scratch().join("silent-sh"),
        "case \"$1\" in\n\
         -l|-lc) exit 1 ;;\n\
         *) exec /bin/sh \"$@\" ;;\n\
         esac",
    );
    fake.ssh().login_shell(&silent);
    let check = SshRemote::new(fake.config(None))
        .check_machine(&|| {})
        .await
        .unwrap();
    let tools = check.tools.unwrap();
    let git = tools.get(Tool::Git).unwrap();
    for system in ["/usr/bin/", "/bin/"] {
        assert!(!git.path.starts_with(system), "{git:?}");
    }
    assert_eq!(git.version_line.as_deref(), Some(stand_in_line(Tool::Git)));
}

#[tokio::test]
async fn the_tools_are_found_on_the_login_shells_path_only() {
    let fake = FakeRemote::new();
    fake.with_tools(&[Tool::ClaudeCode]);
    // The login shell's own `printenv`, and neither the shared tools
    // folder (git's stand-in) nor the system's folders (this machine's
    // git): no git there. The other places the finder adds are the fake
    // machine's own, and empty.
    let own = fake.scratch().join("login-bin");
    std::fs::create_dir(&own).unwrap();
    std::os::unix::fs::symlink("/usr/bin/printenv", own.join("printenv")).unwrap();
    fake.login_path(&[&fake.remote_bin(), &own]);
    let check = SshRemote::new(fake.config(None))
        .check_machine(&|| {})
        .await
        .unwrap();
    let tools = check.tools.unwrap();
    let claude = tools.get(Tool::ClaudeCode).unwrap();
    assert!(
        Path::new(&claude.path).starts_with(fake.remote_bin()),
        "{claude:?}"
    );
    assert_eq!(
        claude.version_line.as_deref(),
        Some("2.1.332 (Claude Code)")
    );
    for tool in [Tool::Git, Tool::Mise, Tool::Agy, Tool::Codex] {
        assert_eq!(tools.get(tool), None, "{tool:?}");
    }
}

/// `fake-ssh` gives a command the fake machine's folders in the place of
/// both of the client's `FINDER_FIXED_DIRS`, quoted as the client quotes
/// an argument: the tools' check run through it never looks in this
/// computer's own. Nothing runs there but `printf` and `echo`.
#[tokio::test]
async fn the_fake_ssh_gives_its_own_folders_for_the_finders_fixed_ones() {
    let fake = FakeRemote::without_daemon();
    let script = Script::new("printf \"%s\" \"$1\"; echo; printf \"%s\" \"$2\"; echo").unwrap();
    let words = FINDER_FIXED_DIRS.map(|dir| ShellWord::new(dir).unwrap());
    let out = Ssh::new(&fake.config(None))
        .run(&script, &words, PATIENCE)
        .await
        .unwrap();
    assert_eq!(
        out.stdout,
        format!(
            "{}\n{}\n",
            text(&fake.ssh().fixed_dir(0)),
            text(&fake.ssh().fixed_dir(1))
        )
    );
}

/// A tool the login shell's `PATH` does not reach, in the first of the two
/// fixed folders the daemon's finder searches, is found there, as the
/// daemon there would find it. The call holds the two folders as they were
/// sent; `fake-ssh` gave the check the fake machine's folders in their
/// place, so none of this computer's was searched.
#[tokio::test]
async fn the_check_finds_a_tool_only_the_daemon_would_find() {
    let fake = FakeRemote::new();
    let codex = fake.ssh().fixed_dir(0).join("codex");
    shell_script(
        &codex,
        "[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n\
         if [ \"$*\" = --version ]; then echo \"codex-cli 0.151.0\"; exit 0; fi\nexit 1",
    );
    // Its first run, here where nothing is bounded: macOS looks at a new
    // program the first time it runs, which can take seconds.
    let warmed = Command::new(&codex)
        .env_clear()
        .env("STAND_IN_WARM_UP", "1")
        .status()
        .unwrap();
    assert!(warmed.success(), "{warmed:?}");
    let check = SshRemote::new(fake.config(None))
        .check_machine(&|| {})
        .await
        .unwrap();
    let tools = check.tools.unwrap();
    let found = tools.get(Tool::Codex).unwrap();
    assert_eq!(found.path, text(&codex));
    assert_eq!(
        found.version_line.as_deref(),
        Some(stand_in_line(Tool::Codex))
    );
    for tool in [Tool::Mise, Tool::ClaudeCode, Tool::Agy] {
        assert_eq!(tools.get(tool), None, "{tool:?}");
    }
    let calls = fake.ssh().calls();
    let sent = calls[1].last().unwrap();
    assert!(
        sent.starts_with("sh -s -- ")
            && sent.ends_with(" '/opt/homebrew/bin' '/usr/local/bin' '~/.smithagents'"),
        "{sent}"
    );
}

#[tokio::test]
async fn a_program_that_never_answers_its_version_costs_five_seconds() {
    let fake = FakeRemote::new();
    fake.with_tools(&Tool::ALL);
    // A wrapper that runs its program as a child and waits for it, as real
    // tools are often installed: the child holds the output open for as
    // long as it lives. Each writes its own pid.
    let (pid_file, child_file) = (
        fake.scratch().join("agy.pid"),
        fake.scratch().join("agy.child"),
    );
    fake.stand_in_tool(
        "agy",
        &format!(
            "printf \"%s\" \"$$\" > {}\n\
             /bin/sh -c 'printf \"%s\" \"$$\" > \"$1\"; exec /bin/sleep 60' sh {}",
            quote(text(&pid_file)).unwrap(),
            quote(text(&child_file)).unwrap()
        ),
    );
    let remote = SshRemote::new(fake.config(None));
    // The first runs of the programs just written (the scratch `ssh`
    // wrapper, and the daemon's wrapper, whose `--version` the machine's
    // check asks) are made here, where nothing is timed: on a busy machine
    // each took seconds. A check runs both, and asks no tool.
    remote.check().await.unwrap();
    let began = Instant::now();
    let check = remote.check_machine(&|| {}).await.unwrap();
    let took = began.elapsed();
    assert!(
        took >= Duration::from_secs(5) && took < Duration::from_secs(15),
        "{took:?}"
    );
    let tools = check.tools.unwrap();
    assert_eq!(tools.get(Tool::Agy).unwrap().version_line, None);
    for tool in [Tool::Git, Tool::Mise, Tool::ClaudeCode, Tool::Codex] {
        assert_eq!(
            tools.get(tool).unwrap().version_line.as_deref(),
            Some(stand_in_line(tool)),
            "{tool:?}"
        );
    }
    // The bound ended the wrapper and its child together.
    // (An orphan is reaped a moment later on Linux.)
    for file in [&pid_file, &child_file] {
        let pid = std::fs::read_to_string(file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        if let Err(ps) = common::wait_until_ended(pid, Duration::from_secs(10)) {
            panic!("{file:?} is left:\n{ps}");
        }
    }
}

#[tokio::test]
async fn the_own_connection_check_never_rides_a_shared_one() {
    let fake = FakeRemote::new();
    fake.with_tools(&Tool::ALL);
    let check = SshRemote::new(fake.config(https_on(7443)))
        .check_machine(&|| {})
        .await
        .unwrap();
    assert_eq!(check.own_connection, Ok(()));
    let calls = fake.ssh().calls();
    assert_eq!(calls.len(), 3);
    let has = |call: &[String], option: &str| call.windows(2).any(|w| w == ["-o", option]);
    for option in [
        "ControlMaster=no",
        "ControlPath=none",
        "ClearAllForwardings=yes",
    ] {
        assert!(has(&calls[2], option), "{option}: {:?}", calls[2]);
    }
    for call in &calls[..2] {
        assert!(has(call, "ClearAllForwardings=yes"), "{call:?}");
        assert!(
            !call.iter().any(|arg| arg.starts_with("ControlPath")),
            "{call:?}"
        );
    }
    // The machine's call takes the nonce, the home, the HTTPS port (a value
    // only: nothing binds it) and the mount table; the tools' call the nonce,
    // the two fixed folders the daemon's finder searches, and the home; the
    // last takes only the nonce.
    assert!(
        calls[0][calls[0].len() - 1].ends_with("' '~/.smithagents' '7443' '/proc/self/mountinfo'"),
        "{:?}",
        calls[0].last()
    );
    assert!(calls[1][calls[1].len() - 1]
        .ends_with("' '/opt/homebrew/bin' '/usr/local/bin' '~/.smithagents'"));
    assert!(
        calls[2][calls[2].len() - 1].starts_with("sh -s -- "),
        "{:?}",
        calls[2].last()
    );
}

#[tokio::test]
async fn a_check_that_ssh_cannot_make_runs_nothing_more() {
    let fake = FakeRemote::new();
    let line = "dev@build.example: Permission denied (publickey).";
    fake.ssh().fail(255, line);
    let err = SshRemote::new(fake.config(None))
        .check_machine(&|| {})
        .await
        .unwrap_err();
    assert_eq!(
        err,
        RemoteError::SshFailed {
            last_line: line.into()
        }
    );
    assert_eq!(fake.ssh().calls().len(), 1);
}

/// The check tells `connected` once, when the machine's first call answered
/// and was read: before the tools' call and the connection of its own. A
/// first call that fails tells it nothing.
#[tokio::test]
async fn the_machine_check_says_when_ssh_got_through() {
    let fake = FakeRemote::new();
    let remote = SshRemote::new(fake.config(None));
    let calls_then = Mutex::new(Vec::new());
    remote
        .check_machine(&|| calls_then.lock().unwrap().push(fake.ssh().calls().len()))
        .await
        .unwrap();
    assert_eq!(
        *calls_then.lock().unwrap(),
        [1],
        "told once, after the machine's call, before the tools'"
    );
    assert_eq!(fake.ssh().calls().len(), 3);
    fake.ssh().fail(
        255,
        "ssh: connect to host build.example port 22: Connection refused",
    );
    let told = AtomicBool::new(false);
    assert!(remote
        .check_machine(&|| told.store(true, SeqCst))
        .await
        .is_err());
    assert!(!told.load(SeqCst));
}

#[tokio::test]
async fn concurrent_control_lock_returns_operation_in_progress() {
    use fs2::FileExt;

    let fake = FakeRemote::new();
    let home = fake.daemon_home();
    let run_dir = home.join("run");
    std::fs::create_dir_all(&run_dir).unwrap();
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(run_dir.join("control.lock"))
        .unwrap();
    lock_file.lock_exclusive().unwrap();

    let remote = SshRemote::new(fake.config(None));
    let err = remote.stop().await.unwrap_err();
    assert_eq!(err, RemoteError::OperationInProgress);
    assert!(!err.retried());
    drop(lock_file);
}
