//! The SSH runner, against `fake-ssh` only: the real `ssh` is never run, and
//! nothing reads this machine's SSH configuration, keys or agent. The "remote
//! machine" is a scratch folder; a forward carries a Unix-domain socket in a
//! private folder to a server on 127.0.0.1.
//!
//! Limits are passed in small where a test needs to reach them, and every
//! wait for something to end is bounded by a generous patience instead of
//! asking it to be fast.

mod common;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use smithagents_client::remote::{
    parse_address, quote, write_tar, Bundle, Destination, InvalidRemote, RemoteConfig, RemoteError,
    RemoteHome, Route, Script, ShellWord, Ssh,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use common::{fake_ssh_bin, pid_alive, FakeSsh};

/// Bounds each wait: a hang is a failure, not a stuck run.
const PATIENCE: Duration = Duration::from_secs(30);
/// Interval of the polls on what no event reports (a process, a port).
const POLL: Duration = Duration::from_millis(25);

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

async fn within<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, fut)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within {PATIENCE:?}"))
}

/// A fake remote in a scratch folder, and a runner for `dev@build.example`
/// with the home `~/.smithagents` that reaches it.
struct Setup {
    scratch: tempfile::TempDir,
    fake: FakeSsh,
    config: RemoteConfig,
    ssh: Ssh,
}

fn setup() -> Setup {
    let scratch = tempfile::tempdir().unwrap();
    let fake = FakeSsh::new(scratch.path());
    let config = fake.config("dev@build.example", "~/.smithagents");
    let ssh = Ssh::new(&config);
    Setup {
        scratch,
        fake,
        config,
        ssh,
    }
}

/// Every file named `pwned` or `pwned2` under `dir`.
fn pwned_files(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            found.extend(pwned_files(&path));
        } else if matches!(entry.file_name().to_str(), Some("pwned" | "pwned2")) {
            found.push(path.display().to_string());
        }
    }
    found
}

/// Prints the number of its arguments, then each one in brackets.
const EACH_ARGUMENT: &str =
    "printf \"%s\" \"$#\"; for a in \"$@\"; do printf \"[%s]\" \"$a\"; done";

/// A test's script, checked as the crate's own are.
fn script(text: &'static str) -> Script {
    Script::new(text).unwrap()
}

/// Arguments for a script, each checked.
fn words(values: &[&str]) -> Vec<ShellWord> {
    values.iter().map(|v| ShellWord::new(v).unwrap()).collect()
}

#[test]
fn a_destination_or_home_that_could_escape_is_refused() {
    let long = "a".repeat(256);
    for d in [
        "-oProxyCommand=x",
        "-p",
        "dev@host name",
        "user@host -oX=y",
        "dev@host;rm",
        "dev@$(x)",
        "dev@`x`",
        "dev@host'x",
        "dev@host\"x",
        "dev@host\tx",
        "dev@-oProxyCommand",
        "a@b@-x",
        "@build.example",
        "dev@",
        "@",
        "a\nb",
        "a\rb",
        "",
        &long,
    ] {
        assert!(Destination::parse(d).is_err(), "{d:?}");
    }
    assert_eq!(Destination::parse(""), Err(InvalidRemote::Empty));
    assert_eq!(Destination::parse(&long), Err(InvalidRemote::TooLong));
    assert_eq!(Destination::parse("-p"), Err(InvalidRemote::Characters));
    for d in ["dev@-x", "@build.example", "dev@"] {
        assert_eq!(
            Destination::parse(d),
            Err(InvalidRemote::Characters),
            "{d:?}"
        );
    }
    for d in [
        "dev@build.example",
        "build",
        "build.example",
        "dev@[2001:db8::1]",
        "[2001:db8::1]",
        "a@b@build.example",
        "dev@build-",
        "dev@host:22",
        "a%b",
        "dev_1@build-2.example",
        &"a".repeat(255),
    ] {
        assert_eq!(Destination::parse(d).unwrap().as_str(), d);
    }

    let long_home = format!("/{}", "a".repeat(1024));
    for h in [
        "relative", "~user/x", "~", "~/it's", "/a\nb", "/a\rb", "/a\0b", "~/a\\", "/a\\b", "",
        &long_home,
    ] {
        assert!(RemoteHome::parse(h).is_err(), "{h:?}");
    }
    assert_eq!(RemoteHome::parse(""), Err(InvalidRemote::Empty));
    assert_eq!(
        RemoteHome::parse("relative"),
        Err(InvalidRemote::NotAbsolute)
    );
    assert_eq!(RemoteHome::parse("~/it's"), Err(InvalidRemote::Characters));
    assert_eq!(RemoteHome::parse("~/a\\"), Err(InvalidRemote::Characters));
    assert_eq!(RemoteHome::parse(&long_home), Err(InvalidRemote::TooLong));
    assert!(RemoteHome::parse("~/.smithagents").is_ok() && RemoteHome::parse("/srv/sa").is_ok());
    assert!(RemoteHome::parse(&long_home[..1024]).is_ok());

    for a in ["dev@build.example", "-x", "", "a b", "host;x", &long] {
        assert!(parse_address(a).is_err(), "{a:?}");
    }
    for a in ["build.example", "192.0.2.1", "2001:db8::1", "[2001:db8::1]"] {
        assert_eq!(parse_address(a).unwrap(), a);
    }

    assert_eq!(quote("a b $(x) `y` \"z\"").unwrap(), "'a b $(x) `y` \"z\"'");
    assert_eq!(quote("").unwrap(), "''");
    assert!(quote("it's").is_err() && quote("a\nb").is_err() && quote("a\rb").is_err());
    assert!(quote("a\\").is_err() && quote("a\0b").is_err());
}

#[test]
fn a_word_or_a_script_that_a_login_shell_could_misread_is_refused() {
    for bad in ["it's", "a\\", "\\'", "a\nb", "a\rb", "a\0b"] {
        assert_eq!(
            ShellWord::new(bad),
            Err(InvalidRemote::Characters),
            "{bad:?}"
        );
        assert_eq!(Script::new(bad), Err(InvalidRemote::Characters), "{bad:?}");
    }
    // fish reads \\ and \' inside single quotes as escapes: with these three
    // words it would run `touch pwned`. The first is refused.
    let hostile = ["a\\", "; touch pwned; #", "x"];
    assert_eq!(ShellWord::new(hostile[0]), Err(InvalidRemote::Characters));
    for ok in [
        "",
        "a b",
        "$HOME",
        "*",
        "x\ty",
        "\"q\"",
        "-oProxyCommand=x",
        "; touch pwned; #",
    ] {
        assert_eq!(ShellWord::new(ok).unwrap().as_str(), ok);
    }
    assert_eq!(script(EACH_ARGUMENT).as_str(), EACH_ARGUMENT);
    // Every home is a word as it is.
    let home = RemoteHome::parse("~/sa $(touch pwned) `touch pwned2`").unwrap();
    assert_eq!(ShellWord::from(&home).as_str(), home.as_str());
}

#[test]
fn an_exclamation_mark_is_refused_for_a_csh_login_shell() {
    // csh and tcsh read `!` as a history event even inside single quotes:
    // `'a[!0-9]b'` is "0: Event not found.", and nothing runs.
    for bad in ["a!b", "!", "[!0-9]", "$!", "a != b", "! kill"] {
        assert_eq!(
            ShellWord::new(bad),
            Err(InvalidRemote::Characters),
            "{bad:?}"
        );
        assert_eq!(Script::new(bad), Err(InvalidRemote::Characters), "{bad:?}");
        assert_eq!(quote(bad), Err(InvalidRemote::Characters), "{bad:?}");
    }
    for bad in ["~/a!b", "/path/to/!home", "~/!"] {
        assert_eq!(
            RemoteHome::parse(bad),
            Err(InvalidRemote::Characters),
            "{bad:?}"
        );
    }
    assert!(serde_json::from_str::<RemoteHome>("\"~/a!b\"").is_err());
}

#[test]
fn a_destination_or_home_read_from_a_file_is_checked_too() {
    let d: Destination = serde_json::from_str("\"dev@build.example\"").unwrap();
    assert_eq!(serde_json::to_string(&d).unwrap(), "\"dev@build.example\"");
    assert!(serde_json::from_str::<Destination>("\"-oProxyCommand=x\"").is_err());
    let h: RemoteHome = serde_json::from_str("\"~/.smithagents\"").unwrap();
    assert_eq!(h.as_str(), "~/.smithagents");
    assert!(serde_json::from_str::<RemoteHome>("\"~/it's\"").is_err());
}

#[test]
fn every_call_has_the_same_options_and_the_destination_after_two_dashes() {
    let s = setup();
    let with_port = Ssh::new(&RemoteConfig {
        ssh_port: Some(2222),
        ..s.config.clone()
    });
    assert_eq!(
        with_port.args("true"),
        [
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPersist=no",
            "-o",
            "ClearAllForwardings=yes",
            "-p",
            "2222",
            "--",
            "dev@build.example",
            "true"
        ]
    );
    assert_eq!(
        s.ssh.args("true"),
        [
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPersist=no",
            "-o",
            "ClearAllForwardings=yes",
            "--",
            "dev@build.example",
            "true"
        ]
    );
}

#[tokio::test]
async fn a_script_runs_on_the_fake_remote_with_its_arguments_as_given() {
    let s = setup();
    let remote = s.fake.remote_home();
    let printf = script("printf \"%s|%s\" \"$HOME\" \"$1\"");
    let out = within(
        "the call",
        s.ssh
            .run(&printf, &words(&["a b $(touch pwned)"]), secs(20)),
    )
    .await
    .unwrap();
    assert_eq!(out.status, 0);
    assert_eq!(
        out.stdout,
        format!("{}|a b $(touch pwned)", remote.display())
    );
    assert!(!remote.join("pwned").exists());

    // The one call made: the options, the destination, and the script and
    // its argument each in single quotes, after `sh -c` and `$0`.
    let command = "sh -c 'printf \"%s|%s\" \"$HOME\" \"$1\"' smithagents 'a b $(touch pwned)'";
    let expected: Vec<String> = s
        .ssh
        .args(command)
        .into_iter()
        .map(|a| a.into_string().unwrap())
        .collect();
    assert_eq!(s.fake.calls(), [expected]);
    // The owner's LocalForward, RemoteForward and DynamicForward are not
    // set up for a command (the check, the start).
    let call = &s.fake.calls()[0];
    let at = call
        .iter()
        .position(|a| a == "ClearAllForwardings=yes")
        .expect("a command clears the owner's forwardings");
    assert_eq!(call[at - 1], "-o");
}

#[tokio::test]
async fn strange_values_reach_the_remote_script_as_one_argument_each() {
    let s = setup();
    let homes = [
        "~/sa $(touch pwned) `touch pwned2`",
        "/path with spaces/*",
        "~/$HOME;x|y&z",
    ];
    for home in homes {
        assert!(RemoteHome::parse(home).is_ok(), "{home:?}");
    }
    let values = [
        homes[0],
        homes[1],
        homes[2],
        "a b",
        "$HOME",
        "*",
        "x\ty",
        "a;b",
        "\"q\"",
        "-oProxyCommand=x",
        "",
    ];
    let each = script(EACH_ARGUMENT);
    let out = within("the call", s.ssh.run(&each, &words(&values), secs(20)))
        .await
        .unwrap();
    let expected: String = values.iter().map(|v| format!("[{v}]")).collect();
    assert_eq!(out.stdout, format!("{}{expected}", values.len()));
    assert_eq!(pwned_files(s.scratch.path()), Vec::<String>::new());
}

#[tokio::test]
async fn the_fake_remote_sees_nothing_of_this_machine() {
    let s = setup();
    let remote = s.fake.remote_home();
    // A login shell on the fake remote reads no profile, not even its own.
    std::fs::write(remote.join(".profile"), "echo profile-was-read\n").unwrap();
    let out = within(
        "the call",
        s.ssh.run(
            &script("env; printf \"login %s\" \"$(\"$SHELL\" -lc env | grep ^PATH=)\"; echo; pwd"),
            &[],
            secs(20),
        ),
    )
    .await
    .unwrap();
    let mut names = Vec::new();
    for line in out.stdout.lines() {
        if let Some((name, _)) = line.split_once('=') {
            names.push(name.to_owned());
        }
    }
    for name in &names {
        assert!(
            [
                "HOME",
                "SHELL",
                "PATH",
                "LC_ALL",
                "PWD",
                "SHLVL",
                "_",
                "OLDPWD",
                "login PATH"
            ]
            .contains(&name.as_str()),
            "the fake remote sees {name}"
        );
    }
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert!(lines.contains(&format!("HOME={}", remote.display()).as_str()));
    assert!(lines.contains(&"PATH=/usr/bin:/bin"));
    assert!(lines.contains(&"LC_ALL=C"));
    let login = s.scratch.path().join("login-sh");
    assert!(lines.contains(&format!("SHELL={}", login.display()).as_str()));
    assert!(lines.contains(&"login PATH=/usr/bin:/bin"));
    assert!(!out.stdout.contains("profile-was-read"));
    // It runs in the fake remote's home.
    assert_eq!(
        std::fs::canonicalize(lines.last().unwrap()).unwrap(),
        std::fs::canonicalize(remote).unwrap()
    );
}

#[tokio::test]
async fn a_command_that_fails_there_is_its_exit_status() {
    let s = setup();
    let out = within(
        "the call",
        s.ssh.run(
            &script("echo first >&2; echo oops >&2; exit 3"),
            &[],
            secs(20),
        ),
    )
    .await
    .unwrap();
    assert_eq!((out.status, out.stdout.as_str()), (3, ""));
    assert_eq!(out.stderr_last_line, "oops");
}

#[tokio::test]
async fn output_is_read_up_to_a_mebibyte() {
    let s = setup();
    let out = within(
        "the call",
        s.ssh
            .run(&script("head -c 1048576 /dev/zero"), &[], secs(20)),
    )
    .await
    .unwrap();
    assert_eq!(out.stdout.len(), 1024 * 1024);
    let err = within(
        "the call",
        s.ssh
            .run(&script("head -c 1048577 /dev/zero"), &[], secs(20)),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, RemoteError::BadAnswer(_)), "{err:?}");
}

#[tokio::test]
async fn ssh_failures_say_what_ssh_said() {
    let s = setup();
    // The texts OpenSSH prints, quoted from its sources and documentation
    // (not from a run of ssh).
    s.fake.fail(255, "Host key verification failed.");
    let err = within("the call", s.ssh.run(&script("true"), &[], secs(20)))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        RemoteError::SshFailed {
            last_line: "Host key verification failed.".into()
        }
    );
    assert!(err.host_key_failure() && !err.retried() && !err.permission_failure());

    s.fake
        .fail(255, "dev@build.example: Permission denied (publickey).");
    let err = within("the call", s.ssh.run(&script("true"), &[], secs(20)))
        .await
        .unwrap_err();
    assert!(err.permission_failure() && !err.retried() && !err.host_key_failure());

    s.fake.fail(
        255,
        "ssh: connect to host build.example port 22: Connection refused",
    );
    let err = within("the call", s.ssh.run(&script("true"), &[], secs(20)))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        RemoteError::SshFailed {
            last_line: "ssh: connect to host build.example port 22: Connection refused".into()
        }
    );
    assert!(!err.permission_failure() && !err.host_key_failure());
}

#[tokio::test]
async fn only_a_missing_ssh_stops_the_link() {
    use std::os::unix::fs::PermissionsExt;

    let s = setup();
    let missing = Ssh::new(&RemoteConfig {
        ssh_program: s.scratch.path().join("no-such-ssh"),
        ..s.config.clone()
    });
    let err = within("the call", missing.run(&script("true"), &[], secs(20)))
        .await
        .unwrap_err();
    assert_eq!(err, RemoteError::SshMissing);
    assert!(!err.retried());

    // A program that is there but cannot be started (here: not executable;
    // in use, too many open files, say) may start the next time.
    let not_a_program = s.scratch.path().join("not-a-program");
    std::fs::write(&not_a_program, "not a program\n").unwrap();
    std::fs::set_permissions(&not_a_program, std::fs::Permissions::from_mode(0o644)).unwrap();
    let unusable = Ssh::new(&RemoteConfig {
        ssh_program: not_a_program.clone(),
        ..s.config.clone()
    });
    let err = within("the call", unusable.run(&script("true"), &[], secs(20)))
        .await
        .unwrap_err();
    let RemoteError::SshFailed { last_line } = &err else {
        panic!("not an SSH failure: {err:?}");
    };
    assert!(
        last_line.starts_with("ssh could not be started: Permission denied"),
        "{last_line}"
    );
    // The system's reason names no path.
    assert!(!last_line.contains("not-a-program"), "{last_line}");
    assert!(err.retried());
    // Its "Permission denied (os error 13)" is not a key the remote refused:
    // retried at the usual pace, without the hint about keys.
    assert!(!err.permission_failure() && !err.host_key_failure());
}

/// Waits until `pid` is gone. At the deadline it is still the process this
/// test started (each one here lives longer than the wait unless killed):
/// it is killed, and the test fails.
async fn assert_gone(pid: u32, what: &str) {
    use rustix::process::{kill_process, Pid, Signal};

    let deadline = Instant::now() + PATIENCE;
    while pid_alive(pid) {
        if Instant::now() >= deadline {
            if let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
                let _ = kill_process(pid, Signal::KILL);
            }
            panic!("{what} was not killed");
        }
        tokio::time::sleep(POLL).await;
    }
}

/// Runs a call through the whole chain once: the scratch `ssh` wrapper,
/// fake-ssh and the fake remote's login shell. The first run of a program
/// just written waits for the system's check of it, which on a busy machine
/// took seconds; a call timed against a short limit is made only after it.
/// Its own limit is patience.
async fn run_each_program_once(s: &Setup) {
    within("the first call", s.ssh.run(&script("true"), &[], secs(20)))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_call_that_does_not_answer_is_given_up_and_killed() {
    let s = setup();
    run_each_program_once(&s).await;
    s.fake.hang();
    // This test needs, within the 2 s limit, the `sh` wrapper to exec
    // fake-ssh and fake-ssh to record and read its call and write hang.pid:
    // the call is killed at the limit, and a fake-ssh killed before it wrote
    // its pid leaves nothing to check. Once each has run once, that takes
    // milliseconds; 2 s leaves room for a stalled machine. Longer would only
    // make the test slower, since it always waits the whole limit.
    let started = Instant::now();
    let err = within("the call", s.ssh.run(&script("true"), &[], secs(2)))
        .await
        .unwrap_err();
    assert_eq!(err, RemoteError::SshTimedOut);
    assert!(err.retried());
    assert!(started.elapsed() >= secs(2), "given up before its limit");
    let pid = s
        .fake
        .hang_pid()
        .expect("fake-ssh did not write its pid within the 2 s limit");
    assert_gone(pid, "the hanging ssh").await;
}

/// The pid a remote command wrote to `file`, once it is there whole.
async fn pid_in(file: &Path) -> u32 {
    within("the pid file", async {
        loop {
            if let Some(pid) = std::fs::read_to_string(file)
                .ok()
                .and_then(|text| text.trim().parse().ok())
            {
                return pid;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
}

#[tokio::test]
async fn a_call_dropped_before_it_ends_leaves_nothing_behind() {
    let s = setup();
    // As a Workspace closed in the middle of a connect drops its call. (The
    // pid is `jobs -p`'s: a script holds no `!`, so no `$!`.)
    let waits = script("sleep 60 & jobs -p > child.pid; wait");
    let pid_file = s.fake.remote_home().join("child.pid");
    let mut call = Box::pin(s.ssh.run(&waits, &[], secs(20)));
    let pid = tokio::select! {
        ended = &mut call => panic!("the call ended before it was dropped: {ended:?}"),
        pid = pid_in(&pid_file) => pid,
    };
    drop(call);
    assert_gone(pid, "the remote command's own process").await;
}

#[tokio::test]
async fn a_call_given_up_leaves_nothing_behind() {
    let s = setup();
    // The remote command starts a process of its own and waits for it: only
    // killing the call's whole process group ends that one too.
    //
    // This test needs, within the 2 s limit, the `sh` wrapper to exec
    // fake-ssh, fake-ssh to start `/bin/sh`, and that one to start `sleep`
    // and write child.pid: the call is killed at the limit, and killed before
    // that it leaves nothing to check. Once each has run once, that takes
    // milliseconds; 2 s leaves room for a stalled machine. Longer would only
    // make the test slower, since it always waits the whole limit.
    run_each_program_once(&s).await;
    let waits = script("sleep 60 & jobs -p > child.pid; wait");
    let err = within("the call", s.ssh.run(&waits, &[], secs(2)))
        .await
        .unwrap_err();
    assert_eq!(err, RemoteError::SshTimedOut);
    let pid = std::fs::read_to_string(s.fake.remote_home().join("child.pid"))
        .expect("the remote command did not start its process within the 2 s limit");
    assert_gone(
        pid.trim().parse().unwrap(),
        "the remote command's own process",
    )
    .await;
}

#[tokio::test]
async fn the_route_comes_from_ssh_g() {
    let s = setup();
    s.fake
        .answer_g("user dev\nhostname 127.0.0.1\nport 22\nproxycommand none\nproxyjump none\n");
    assert_eq!(
        within("ssh -G", s.ssh.route()).await.unwrap(),
        Route::Direct {
            host: "127.0.0.1".into()
        }
    );
    s.fake
        .answer_g("hostname build.example\nproxyjump bastion\n");
    assert_eq!(
        within("ssh -G", s.ssh.route()).await.unwrap(),
        Route::Proxied {
            host: "build.example".into()
        }
    );
    s.fake
        .answer_g("hostname build.example\nproxycommand nc -X connect %h %p\n");
    assert_eq!(
        within("ssh -G", s.ssh.route()).await.unwrap(),
        Route::Proxied {
            host: "build.example".into()
        }
    );
    // The -G call has no BatchMode and no command.
    assert_eq!(
        s.fake.calls()[0],
        ["-G", "--", "dev@build.example"].map(String::from)
    );
    let with_port = Ssh::new(&RemoteConfig {
        ssh_port: Some(2222),
        ..s.config.clone()
    });
    within("ssh -G", with_port.route()).await.unwrap();
    assert_eq!(
        s.fake.calls().last().unwrap(),
        &["-G", "-p", "2222", "--", "dev@build.example"].map(String::from)
    );

    // No hostname, or one that could be read as something else: not an
    // address to use.
    for g in ["user dev\n", "hostname -oProxyCommand=x\n"] {
        s.fake.answer_g(g);
        let err = within("ssh -G", s.ssh.route()).await.unwrap_err();
        assert!(matches!(err, RemoteError::BadAnswer(_)), "{g:?}: {err:?}");
    }
    s.fake
        .fail(255, "command-line line 0: garbage at end of line");
    assert_eq!(
        within("ssh -G", s.ssh.route()).await.unwrap_err(),
        RemoteError::SshFailed {
            last_line: "command-line line 0: garbage at end of line".into()
        }
    );
}

/// What `Ssh::run_with_input` passes before the destination, in order: a
/// command's options, then the copy's own.
const INPUT_OPTIONS: [&str; 17] = [
    "-T",
    "-o",
    "BatchMode=yes",
    "-o",
    "ConnectTimeout=10",
    "-o",
    "ServerAliveInterval=15",
    "-o",
    "ServerAliveCountMax=3",
    "-o",
    "ControlMaster=no",
    "-o",
    "ControlPersist=no",
    "-o",
    "ClearAllForwardings=yes",
    "-o",
    "Compression=yes",
];

#[tokio::test]
async fn standard_input_reaches_the_remote_command_as_it_is_written() {
    let s = setup();
    let sent: Vec<u8> = (0..3 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    let input = sent.clone();
    let progress = Mutex::new(Vec::new());
    let out = within(
        "the call",
        s.ssh.run_with_input(
            &script("cat > got"),
            &[],
            // In pieces that are no chunk's size.
            move |w| input.chunks(7777).try_for_each(|piece| w.write_all(piece)),
            &|n| progress.lock().unwrap().push(n),
            secs(20),
            secs(20),
        ),
    )
    .await
    .unwrap();
    assert_eq!(out.status, 0);
    assert!(std::fs::read(s.fake.remote_home().join("got")).unwrap() == sent);
    // Each chunk of 64 KiB, as ssh took it.
    let taken: Vec<u64> = (1..=48).map(|n| n * 64 * 1024).collect();
    assert_eq!(progress.into_inner().unwrap(), taken);
    let mut expected: Vec<String> = INPUT_OPTIONS.map(String::from).to_vec();
    expected.extend([
        "--".to_owned(),
        "dev@build.example".to_owned(),
        "sh -c 'cat > got' smithagents".to_owned(),
    ]);
    assert_eq!(s.fake.calls(), [expected]);
    // A plain run is not compressed.
    within("the call", s.ssh.run(&script("true"), &[], secs(20)))
        .await
        .unwrap();
    let plain = &s.fake.calls()[1];
    assert!(plain
        .windows(2)
        .any(|w| w == ["-o", "ClearAllForwardings=yes"]));
    assert!(
        !plain.iter().any(|a| a.contains("Compression")),
        "{plain:?}"
    );
}

#[tokio::test]
async fn a_copy_without_progress_is_given_up() {
    let s = setup();
    // The time below is the stall's and the kill's: the first run of the
    // programs just written (the `ssh` wrapper, fake-ssh) is made first,
    // since on a busy machine it took seconds.
    run_each_program_once(&s).await;
    // It reads nothing: once the pipe to it is full, nothing more is taken.
    s.fake.hang();
    let hung = s.fake.control_dir().join("hang.pid");
    let started = Instant::now();
    let err = within(
        "the call",
        s.ssh.run_with_input(
            &script("cat > got"),
            &[],
            // A byte at a time, each taken into the pipe at once, until
            // fake-ssh hangs; then more than the pipe holds. So the stall
            // begins once there is a hanging fake-ssh to kill.
            move |w| {
                let deadline = Instant::now() + PATIENCE;
                while !hung.exists() && Instant::now() < deadline {
                    w.write_all(b"x")?;
                    w.flush()?;
                    std::thread::sleep(POLL);
                }
                w.write_all(&vec![7u8; 8 * 1024 * 1024])
            },
            &|_| {},
            Duration::from_millis(300),
            secs(20),
        ),
    )
    .await
    .unwrap_err();
    assert_eq!(err, RemoteError::SshTimedOut);
    assert!(started.elapsed() < secs(5), "{:?}", started.elapsed());
    let pid = s
        .fake
        .hang_pid()
        .expect("fake-ssh never hung: it wrote no pid within the patience");
    let deadline = Instant::now() + secs(5);
    while pid_alive(pid) {
        assert!(Instant::now() < deadline, "the hanging ssh was not killed");
        tokio::time::sleep(POLL).await;
    }
}

/// A copy dropped while it sends (as when its caller goes) kills the
/// call's process group before it closes the standard input: the remote
/// command never sees its input end.
#[tokio::test]
async fn a_dropped_copy_is_killed_before_its_input_ends() {
    let s = setup();
    let says = script("cat > got; echo ended > ended");
    let got = s.fake.remote_home().join("got");
    let mut call = Box::pin(s.ssh.run_with_input(
        &says,
        &[],
        |w| {
            w.write_all(&[1u8; 64 * 1024])?;
            w.flush()?;
            // Then nothing more for a while: the call is dropped meanwhile.
            std::thread::sleep(secs(10));
            Ok(())
        },
        &|_| {},
        secs(20),
        secs(20),
    ));
    let arrived = async {
        while std::fs::metadata(&got).map_or(0, |m| m.len()) < 64 * 1024 {
            tokio::time::sleep(POLL).await;
        }
    };
    tokio::select! {
        ended = &mut call => panic!("the call ended before it was dropped: {ended:?}"),
        () = within("the bytes sent", arrived) => {}
    }
    let pid = s.fake.pid(0).expect("fake-ssh wrote its pid");
    drop(call);
    assert_gone(pid, "the copy's ssh").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !s.fake.remote_home().join("ended").exists(),
        "the remote command saw its input end"
    );
}

#[tokio::test]
async fn an_ssh_that_ends_before_its_input_says_why() {
    let s = setup();
    // It exits before it reads anything: the writer meets a broken pipe.
    s.fake.fail(255, "Connection closed by 192.0.2.1 port 22");
    let err = within(
        "the call",
        s.ssh.run_with_input(
            &script("cat > got"),
            &[],
            |w| w.write_all(&vec![7u8; 8 * 1024 * 1024]),
            &|_| {},
            secs(20),
            secs(20),
        ),
    )
    .await
    .unwrap_err();
    assert_eq!(
        err,
        RemoteError::SshFailed {
            last_line: "Connection closed by 192.0.2.1 port 22".into()
        }
    );
}

/// What fails on this side while the stream is written fails the call, even
/// where the other machine reads all it is sent and then answers success
/// (as a `tar` that reads to its end would): the call is killed first.
#[tokio::test]
async fn an_input_that_fails_fails_the_call_whatever_the_remote_answers() {
    let s = setup();
    let answers = script("cat > got; echo copied=1");
    // A bundle whose second file grew after it was read: its stream fails
    // there, after the daemon's 300 KiB were sent.
    let folder = s.scratch.path().join("bundle");
    std::fs::create_dir_all(folder.join("plugins")).unwrap();
    std::fs::write(folder.join("smithagentsd"), vec![b'x'; 300 * 1024]).unwrap();
    std::fs::write(folder.join("plugins").join("big.bin"), [0u8; 1024]).unwrap();
    let bundle = Bundle::read(&folder).unwrap();
    std::fs::write(folder.join("plugins").join("big.bin"), [0u8; 2048]).unwrap();
    let err = within(
        "the call",
        s.ssh.run_with_input(
            &answers,
            &[],
            move |w| write_tar(&bundle, w),
            &|_| {},
            secs(20),
            secs(20),
        ),
    )
    .await
    .unwrap_err();
    assert_eq!(
        err,
        RemoteError::BadAnswer(
            "what was sent could not be read: plugins/big.bin: changed after the bundle was read"
                .into()
        )
    );
    // One that fails before it wrote a byte.
    let err = within(
        "the call",
        s.ssh.run_with_input(
            &answers,
            &[],
            |_| Err(std::io::Error::other("the disk went away")),
            &|_| {},
            secs(20),
            secs(20),
        ),
    )
    .await
    .unwrap_err();
    assert_eq!(
        err,
        RemoteError::BadAnswer("what was sent could not be read: the disk went away".into())
    );
}

/// A TCP server on 127.0.0.1 that writes back what it reads; it stands for
/// the daemon's port on the remote.
async fn echo_server() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut from, mut to) = stream.split();
                let _ = tokio::io::copy(&mut from, &mut to).await;
            });
        }
    });
    port
}

/// What the runner's forward passes before its `-L`, in order.
const FORWARD_OPTIONS: [&str; 20] = [
    "-T",
    "-o",
    "BatchMode=yes",
    "-o",
    "ConnectTimeout=10",
    "-o",
    "ServerAliveInterval=15",
    "-o",
    "ServerAliveCountMax=3",
    "-o",
    "ControlMaster=no",
    "-o",
    "ControlPersist=no",
    "-N",
    "-o",
    "ExitOnForwardFailure=yes",
    "-o",
    "StreamLocalBindMask=0177",
    "-o",
    "ControlPath=none",
];

/// [`FORWARD_OPTIONS`], `-L spec`, `--` and the destination.
fn forward_args(spec: &str) -> Vec<&str> {
    let mut args = FORWARD_OPTIONS.to_vec();
    args.extend(["-L", spec, "--", "dev@build.example"]);
    args
}

/// The socket a recorded forward call listens on: its `-L` up to the first
/// `:`.
fn socket_of(call: &[String]) -> PathBuf {
    let at = call
        .iter()
        .position(|a| a == "-L")
        .expect("a forward has -L");
    let (socket, _) = call[at + 1]
        .split_once(':')
        .expect("-L <socket>:127.0.0.1:<port>");
    PathBuf::from(socket)
}

/// Whether `dir` sits right in the system's temporary folder or in `/tmp`.
fn right_in_a_temporary_folder(dir: &Path) -> bool {
    let parent = std::fs::canonicalize(dir.parent().unwrap()).unwrap();
    [std::env::temp_dir(), PathBuf::from("/tmp")]
        .iter()
        .any(|base| std::fs::canonicalize(base).is_ok_and(|base| base == parent))
}

/// The pid a hanging fake-ssh wrote, once it is there.
async fn hang_pid_of(fake: &FakeSsh) -> u32 {
    within("hang.pid", async {
        loop {
            if let Some(pid) = fake.hang_pid() {
                return pid;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
}

#[tokio::test]
async fn a_forward_carries_a_private_socket_to_a_loopback_port_and_ends_with_its_handle() {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};

    let s = setup();
    let echo_port = echo_server().await;
    let forward = within("the forward", s.ssh.forward(echo_port))
        .await
        .unwrap();
    let socket = forward.socket().to_owned();
    let dir = socket.parent().unwrap().to_owned();
    // Its Debug names no path.
    assert_eq!(format!("{forward:?}"), "Forward { .. }");

    // A socket in a fresh folder of this user's alone, right in a temporary
    // folder, on a path ssh reads as it is.
    let text = socket.to_str().unwrap();
    assert!(text.len() <= 100, "{} bytes: {text}", text.len());
    assert!(!text.contains([':', '\\', '%', '$']), "{text}");
    for name in [dir.file_name().unwrap(), socket.file_name().unwrap()] {
        let name = name.to_str().unwrap();
        assert!(
            name.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "{name}"
        );
    }
    assert!(right_in_a_temporary_folder(&dir), "{}", dir.display());
    let mode = std::fs::symlink_metadata(&dir)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    assert!(std::fs::symlink_metadata(&socket)
        .unwrap()
        .file_type()
        .is_socket());

    let mut stream = tokio::net::UnixStream::connect(&socket).await.unwrap();
    stream.write_all(b"ping").await.unwrap();
    let mut back = [0u8; 4];
    within("the echo", stream.read_exact(&mut back))
        .await
        .unwrap();
    assert_eq!(&back, b"ping");
    drop(stream);

    let mut expected: Vec<String> = FORWARD_OPTIONS.map(String::from).to_vec();
    expected.extend([
        "-L".to_owned(),
        format!("{text}:127.0.0.1:{echo_port}"),
        "--".to_owned(),
        "dev@build.example".to_owned(),
    ]);
    assert_eq!(s.fake.calls(), [expected]);
    // It would clear the forward's own -L too.
    assert!(
        !s.fake.calls()[0]
            .iter()
            .any(|a| a.starts_with("ClearAllForwardings")),
        "a forward clears its forwardings"
    );

    let pid = s.fake.pid(0).expect("fake-ssh wrote its pid");
    forward.close().await;
    // Its ssh was killed and reaped first, then its socket and folder removed.
    assert!(!dir.exists(), "the forward's folder is left");
    assert_gone(pid, "the forward's ssh").await;
}

#[tokio::test]
async fn a_forward_that_cannot_bind_fails_with_ssh_s_line() {
    let s = setup();
    s.fake.fail(255, "Could not request local forwarding.");
    let err = within("the forward", s.ssh.forward(1)).await.unwrap_err();
    assert_eq!(
        err,
        RemoteError::ForwardFailed {
            last_line: "Could not request local forwarding.".into()
        }
    );
    assert!(err.retried());
    // Nothing is left: not its folder, not its ssh.
    let dir = socket_of(&s.fake.calls()[0]).parent().unwrap().to_owned();
    assert!(!dir.exists(), "the forward's folder is left");
    assert_gone(s.fake.pid(0).unwrap(), "the forward's ssh").await;
}

#[tokio::test]
async fn a_forward_dropped_before_it_is_ready_leaves_nothing_behind() {
    let s = setup();
    // Its ssh never listens: the forward waits until it is dropped, as a
    // Workspace closed in the middle of a connect drops it.
    s.fake.hang();
    let mut forward = Box::pin(s.ssh.forward(7443));
    let pid = tokio::select! {
        ended = &mut forward => panic!("the forward ended before it was dropped: {ended:?}"),
        pid = hang_pid_of(&s.fake) => pid,
    };
    let dir = socket_of(&s.fake.calls()[0]).parent().unwrap().to_owned();
    assert!(dir.exists());
    drop(forward);
    within("the forward's folder cleanup", async {
        while dir.exists() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    assert_gone(pid, "the forward's ssh").await;
}

/// Runs the built `fake-ssh` itself with `args`, `FAKE_SSH_DIR` set on it
/// alone (or not at all), and returns how it ended; it is killed if it has
/// not ended within the patience.
fn run_fake_ssh(dir: Option<&Path>, args: &[&str]) -> Output {
    let mut cmd = Command::new(fake_ssh_bin());
    cmd.args(args)
        .env_remove("FAKE_SSH_DIR")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = dir {
        cmd.env("FAKE_SSH_DIR", dir);
    }
    let mut child = cmd.spawn().unwrap();
    let deadline = Instant::now() + PATIENCE;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("fake-ssh {args:?} did not end");
        }
        std::thread::sleep(POLL);
    }
    child.wait_with_output().unwrap()
}

#[test]
fn fake_ssh_keeps_to_its_contract() {
    use std::os::unix::fs::DirBuilderExt;

    let s = setup();
    let out = run_fake_ssh(None, &["--", "dev@build.example", "true"]);
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "fake-ssh: FAKE_SSH_DIR is not set\n"
    );

    // A socket path that is taken: OpenSSH's lines for it, quoted from its
    // sources (unix_listener, then ssh_init_forwarding), not from a run.
    let private = s.scratch.path().join("private");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&private)
        .unwrap();
    let taken = private.join("taken");
    let _listener = std::os::unix::net::UnixListener::bind(&taken).unwrap();
    let dir = s.fake.control_dir();
    let spec = format!("{}:127.0.0.1:9", taken.display());
    let out = run_fake_ssh(Some(dir), &forward_args(&spec));
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!(
            "unix_listener: cannot bind to path {}: Address already in use\n\
             Could not request local forwarding.\n",
            taken.display()
        )
    );

    // Refused, and nothing is bound: the TCP form, another connect end, a
    // folder others can enter, a folder outside the temporary folders.
    let open = s.scratch.path().join("open");
    std::fs::DirBuilder::new()
        .mode(0o755)
        .create(&open)
        .unwrap();
    let in_private = private.join("a");
    let in_open = open.join("a");
    for (spec, says) in [
        (
            "127.0.0.1:1:127.0.0.1:80".to_owned(),
            "127.0.0.1:1:127.0.0.1:80",
        ),
        (format!("{}:10.0.0.1:80", in_private.display()), "10.0.0.1"),
        (format!("{}:127.0.0.1:80", in_open.display()), "private"),
        ("/a:127.0.0.1:80".to_owned(), "temporary"),
    ] {
        let out = run_fake_ssh(Some(dir), &forward_args(&spec));
        assert_eq!(out.status.code(), Some(255), "{spec}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.starts_with("fake-ssh: ") && stderr.contains(says),
            "{spec}: {stderr}"
        );
    }
    assert!(!in_private.exists() && !in_open.exists());

    // Its arguments are read before `fail` or `hang` apply: a call that
    // lost an option fails as such, whatever the test asked fake-ssh to do.
    s.fake.fail(7, "the line a test asked for");
    s.fake.hang();
    let out = run_fake_ssh(Some(dir), &["-T", "--", "dev@build.example", "true"]);
    assert_eq!(out.status.code(), Some(255));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.starts_with("fake-ssh: ") && stderr.contains("BatchMode=yes"),
        "{stderr}"
    );
}

#[tokio::test]
async fn multiline_host_key_stderr_still_classifies_as_non_retryable() {
    let s = setup();
    s.fake.fail(
        255,
        "Host key verification failed.\n\
         Please contact your system administrator.\n\
         Connection closed by 192.0.2.1 port 22",
    );
    let err = within("the call", s.ssh.run(&script("true"), &[], secs(20)))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        RemoteError::SshFailed {
            last_line: "Host key verification failed.".into()
        }
    );
    assert!(err.host_key_failure());
    assert!(!err.retried());
}

#[tokio::test]
async fn run_stdin_script_delivers_multiline_script_with_single_quotes() {
    let s = setup();
    let multi = Script::stdin("x='hello \\ world!'\nprintf '%s|%s\\n' \"$x\" \"$1\"\n");
    let out = within(
        "stdin script",
        s.ssh.run_stdin_script(
            &multi,
            &words(&["arg with spaces & $(echo nope)"]),
            secs(20),
        ),
    )
    .await
    .unwrap();
    assert_eq!(out.status, 0);
    assert_eq!(
        out.stdout,
        "hello \\ world!|arg with spaces & $(echo nope)\n"
    );
}

#[tokio::test]
async fn call_with_input_propagates_non_broken_pipe_input_error() {
    let s = setup();
    let err = within(
        "failing input callback",
        s.ssh.run_with_input(
            &script("true"),
            &[],
            |_w| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "tar boom",
                ))
            },
            &|_| {},
            secs(20),
            secs(20),
        ),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, RemoteError::BadAnswer(msg) if msg.contains("tar boom")),
        "{err:?}"
    );
}
