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
//! The fake remote's `PATH` is `/usr/bin:/bin`, where this machine has no
//! `busctl` and no `systemd-run`. On a Linux machine with systemd where the
//! test user lingers, a start here would ask that machine's real `busctl` (a
//! read) through its real `timeout`, and its real `systemd-run --user` probe
//! would fail: `fake-ssh` clears the environment, so there is no
//! `XDG_RUNTIME_DIR` (nor `DBUS_SESSION_BUS_ADDRESS`) to reach the user's
//! own bus by. The start then goes on as before, which is harmless.

mod common;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use smithagents_client::remote::{
    quote, DaemonFound, Remote, RemoteError, Ssh, SshRemote, START_SCRIPT,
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
        command.starts_with("sh -c '") && command.ends_with("' smithagents '~/.smithagents'"),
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
        "sh -c {} smithagents {} {}",
        quote(START_SCRIPT.as_str()).unwrap(),
        quote("~/.smithagents").unwrap(),
        quote("127.0.0.1:0").unwrap()
    );
    let args = Ssh::new(&config).args(&command);
    let program = config.ssh_program.clone();
    let (sent, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let out = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .output();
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
    let first = stdout.lines().next().unwrap_or_default();
    // started=0 here is a daemon slower than the start's 10 s.
    assert!(first == "started=1" || first == "started=0", "{first}");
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
    // The folder is the daemon's alone.
    let mode = std::fs::metadata(&run).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);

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
        "echo \"the profile cannot be read\" >&2\nexit 1",
    );
    fake.ssh().login_shell(&shell);
    // Without HTTPS, too: no --listen.
    let remote = SshRemote::new(fake.config(None));
    let info = start_patiently(&remote, &fake, &home).await;
    assert_eq!(fake.started_path(&home), "/usr/bin:/bin");
    assert_eq!(
        fake.started_args(&home),
        ["--home", text(&home), "--no-idle-exit"]
    );
    assert_eq!(info.tls, None);
}
