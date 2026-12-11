//! `ensure_daemon` and the typed client against the real `smithagentsd`, plus
//! error and event-stream handling against stub servers.

mod common;

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use fs2::FileExt;
use futures::{SinkExt, Stream, StreamExt};
use hmac::{Hmac, Mac};
use serde_json::json;
use sha2::Sha256;
use smithagents_client::{
    ensure_daemon, Client, ClientError, EnsureError, EventStreamError, Health, SpawnOptions,
};
use smithagents_core::agent::{AddSourceControl, AgentState, ChatMessage, Role};
use smithagents_core::daemon::{lockfile_path, read_lockfile, DaemonInfo, HostInfo};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, MessageId};
use smithagents_core::program::ProgramState;
use smithagents_core::{PROTOCOL, VERSION};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message;

use common::{
    claude_fixture, daemon_bin, ensure_ready, fake_claude, init_repo,
    seq_after_the_start_sign_in_check, shell_script, TestHome, K,
};

/// Bounds each wait in these tests: a hang is a failure, not a stuck run.
const PATIENCE: Duration = Duration::from_secs(30);
/// Bounds each test as a whole.
const TEST_DEADLINE: Duration = Duration::from_secs(60);
/// No process can have this pid: it is above every platform's pid limit.
const DEAD_PID: u32 = i32::MAX as u32;

/// Bounds a whole test body, on top of the finer `within` bounds inside it.
/// The daemon binary is resolved first, so a cold build of it, and its
/// first run, which macOS can hold for seconds ([`daemon_bin`] runs it once
/// with `--version`), never count against (and are never reported as) a
/// test running out of time or a daemon not ready in time. The scripts these
/// tests write in its place are run once as they are written
/// ([`shell_script`]).
async fn bounded<T>(test: impl Future<Output = T>) -> T {
    daemon_bin();
    tokio::time::timeout(TEST_DEADLINE, test)
        .await
        .unwrap_or_else(|_| panic!("the test did not finish within {TEST_DEADLINE:?}"))
}

async fn within<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, fut)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within {PATIENCE:?}"))
}

/// `ensure_daemon` for this crate's version, panicking with the daemon log.
async fn ensure(home: &TestHome) -> Client {
    within(
        "ensure_daemon",
        ensure_daemon(home.path(), daemon_bin(), VERSION),
    )
    .await
    .unwrap_or_else(|e| panic!("ensure_daemon failed: {e}; daemon log:\n{}", home.log()))
}

/// A client for a daemon a test only uses, not one whose start it is
/// about: [`ensure_ready`], which asks again while the daemon is starting.
async fn ready(home: &TestHome, options: &SpawnOptions) -> Client {
    ensure_ready(home, daemon_bin(), options).await
}

fn write_lockfile(home: &TestHome, info: &DaemonInfo) {
    let path = lockfile_path(home.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_vec(info).unwrap()).unwrap();
}

/// A loopback port with nothing listening on it.
fn closed_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

async fn next_event(
    stream: &mut (impl Stream<Item = Result<Event, EventStreamError>> + Unpin),
) -> Option<Event> {
    match within("the next event", stream.next()).await {
        Some(Ok(event)) => Some(event),
        Some(Err(err)) => panic!("unexpected event stream error: {err}"),
        None => None,
    }
}

// ------------------------------------------------------------ ensure_daemon

#[tokio::test]
async fn ensure_starts_daemon_when_none_running() {
    let home = TestHome::new();
    bounded(async {
        assert_eq!(read_lockfile(home.path()).unwrap(), None);

        let client = ensure(&home).await;
        // The start's sign-in check publishes K events (see `common::K`).
        seq_after_the_start_sign_in_check(&client, K).await;
        let health = client.health().await.unwrap();
        let info = read_lockfile(home.path())
            .unwrap()
            .expect("the started daemon wrote its lockfile");
        assert_eq!(health.pid, info.pid);
        assert_eq!(health.version, VERSION);
        assert_eq!(health.running_agents, 0);
        assert_eq!(health.latest_seq, K);
        // Not the whole answer: it holds the home of the user running the test.
        assert_eq!(health.instance_id.len(), 16, "{:?}", health.instance_id);
        assert!(health.instance_id.chars().all(|c| c.is_ascii_hexdigit()));

        // Detached into its own process group, so signals aimed at the caller's
        // group (ctrl-c in a terminal) do not reach it.
        let pid = rustix::process::Pid::from_raw(info.pid as i32).unwrap();
        assert_eq!(rustix::process::getpgid(Some(pid)).unwrap(), pid);
        // Its output is appended to run/daemon.log.
        assert!(
            home.log().contains("listening on 127.0.0.1"),
            "daemon log:\n{}",
            home.log()
        );
    })
    .await;
}

#[tokio::test]
async fn ensure_reuses_running_daemon() {
    let home = TestHome::new();
    bounded(async {
        let first = ensure(&home).await.health().await.unwrap();
        let info = read_lockfile(home.path()).unwrap();

        let second = ensure(&home).await.health().await.unwrap();
        assert_eq!(second.pid, first.pid);
        assert_eq!(
            read_lockfile(home.path()).unwrap(),
            info,
            "lockfile rewritten"
        );
    })
    .await;
}

#[tokio::test]
async fn ensure_replaces_stale_lockfile() {
    let home = TestHome::new();
    bounded(async {
        let stale = DaemonInfo {
            pid: DEAD_PID,
            port: closed_port(),
            token: "stale".into(),
            version: VERSION.into(),
            tls: None,
        };
        write_lockfile(&home, &stale);

        let health = ensure(&home).await.health().await.unwrap();
        assert_ne!(health.pid, DEAD_PID);
        let info = read_lockfile(home.path()).unwrap().unwrap();
        assert_eq!(info.pid, health.pid);
        assert_ne!(info.token, stale.token);
    })
    .await;
}

#[tokio::test]
async fn ensure_starts_over_unreachable_lockfile_whose_pid_is_alive() {
    // The pid may have been reused by an unrelated process (here: this test),
    // so the lockfile is not deleted, but the new daemon takes over anyway.
    let home = TestHome::new();
    bounded(async {
        let unreachable = DaemonInfo {
            pid: std::process::id(),
            port: closed_port(),
            token: "unreachable".into(),
            version: VERSION.into(),
            tls: None,
        };
        write_lockfile(&home, &unreachable);

        let health = ensure(&home).await.health().await.unwrap();
        assert_ne!(health.pid, std::process::id());
        assert_eq!(read_lockfile(home.path()).unwrap().unwrap().pid, health.pid);
    })
    .await;
}

#[tokio::test]
async fn ensure_reports_version_mismatch() {
    let home = TestHome::new();
    bounded(async {
        let client = ensure(&home).await;
        let before = client.health().await.unwrap();

        let err = within(
            "ensure_daemon",
            ensure_daemon(home.path(), daemon_bin(), "0.0.0-other"),
        )
        .await
        .expect_err("a different version must not be accepted");
        match err {
            EnsureError::VersionMismatch { running, expected } => {
                assert_eq!(running, VERSION);
                assert_eq!(expected, "0.0.0-other");
            }
            other => panic!("expected VersionMismatch, got {other:?}"),
        }
        // Nothing was restarted: the caller decides.
        assert_eq!(client.health().await.unwrap().pid, before.pid);
        assert_eq!(read_lockfile(home.path()).unwrap().unwrap().pid, before.pid);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn ensure_concurrent_calls_share_one_daemon() {
    let home = TestHome::new();
    bounded(async {
        let bin = daemon_bin();
        let calls: Vec<_> = (0..8)
            .map(|_| {
                let path = home.path().to_owned();
                tokio::spawn(async move { ensure_daemon(&path, bin, VERSION).await })
            })
            .collect();
        let results = within(
            "8 concurrent ensure_daemon calls",
            futures::future::join_all(calls),
        )
        .await;

        let mut pids = HashSet::new();
        for result in results {
            let client = result
                .unwrap()
                .unwrap_or_else(|e| panic!("ensure_daemon failed: {e}; log:\n{}", home.log()));
            pids.insert(client.health().await.unwrap().pid);
        }
        assert_eq!(pids.len(), 1, "callers reached different daemons: {pids:?}");
        let pid = pids.into_iter().next().unwrap();
        assert_eq!(read_lockfile(home.path()).unwrap().unwrap().pid, pid);
    })
    .await;
}

#[tokio::test]
async fn ensure_does_not_hang_on_an_unresponsive_port() {
    // The kernel completes connections to a bound socket nobody accepts on,
    // so a request to it waits forever without the health timeout.
    let hung = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let home = TestHome::new();
    bounded(async {
        write_lockfile(
            &home,
            &DaemonInfo {
                pid: std::process::id(),
                port: hung.local_addr().unwrap().port(),
                token: "hung".into(),
                version: VERSION.into(),
                tls: None,
            },
        );

        let health = ensure(&home).await.health().await.unwrap();
        assert_eq!(read_lockfile(home.path()).unwrap().unwrap().pid, health.pid);
    })
    .await;
}

/// Number of lines `script_starts_line` appended to `file`.
fn starts(file: &std::path::Path) -> usize {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .count()
}

/// A script line recording each start of a fake daemon in `file`.
fn script_starts_line(file: &std::path::Path) -> String {
    format!("echo start >> '{}'", file.display())
}

#[tokio::test]
async fn ensure_deletes_only_a_stale_lockfile() {
    // `ensure` never unlinks `daemon.json` directly: instance ownership is
    // determined by `<home>/run/daemon.lock` (owned by `smithagentsd`). A
    // stale `daemon.json` without an active lock is ignored and not probed.
    let home = TestHome::new();
    bounded(async {
        let failing = shell_script(&home.scratch().join("failing-daemon"), "exit 1");
        let (stale_port, heads) = impostor(json!({
            "version": VERSION, "pid": DEAD_PID, "running_agents": 0, "ws_clients": 0,
        }))
        .await;
        let stale = DaemonInfo {
            pid: DEAD_PID,
            port: stale_port,
            token: "stale".into(),
            version: VERSION.into(),
            tls: None,
        };
        write_lockfile(&home, &stale);

        let err = within(
            "ensure_daemon",
            ensure_daemon(home.path(), &failing, VERSION),
        )
        .await
        .expect_err("the daemon binary fails");
        let log = home.path().join("run").join("daemon.log");
        assert!(
            matches!(
                &err,
                EnsureError::Exited { bin, status, log: named }
                    if *bin == failing && status.code() == Some(1) && *named == log
            ),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!(
                "{} exited with exit status: 1 before it was ready; see {}",
                failing.display(),
                log.display()
            )
        );
        // Never probed and never mutated `daemon.json`; `ensure` does not create `daemon.lock`.
        assert!(heads.lock().unwrap().is_empty());
        assert_eq!(read_lockfile(home.path()).unwrap(), Some(stale.clone()));
        assert!(!home.path().join("run").join("daemon.lock").exists());

        // Even with a live pid in `daemon.json`, without `daemon.lock` held it is ignored.
        let alive = DaemonInfo {
            pid: std::process::id(),
            ..stale
        };
        write_lockfile(&home, &alive);
        within(
            "ensure_daemon",
            ensure_daemon(home.path(), &failing, VERSION),
        )
        .await
        .expect_err("the daemon binary fails");
        assert!(heads.lock().unwrap().is_empty());
        assert_eq!(read_lockfile(home.path()).unwrap(), Some(alive));
        assert!(!home.path().join("run").join("daemon.lock").exists());
    })
    .await;
}

#[tokio::test]
async fn ensure_creates_the_home_owner_only() {
    // The home (transcripts, worktrees, the lockfile's run/) is created by
    // whoever comes first; here the client, since this daemon fails at once.
    use std::os::unix::fs::PermissionsExt;
    let home = TestHome::new();
    bounded(async {
        let failing = shell_script(&home.scratch().join("failing-daemon"), "exit 1");
        assert!(!home.path().exists());
        within(
            "ensure_daemon",
            ensure_daemon(home.path(), &failing, VERSION),
        )
        .await
        .expect_err("the daemon binary fails");
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(home.path()), 0o700);
        assert_eq!(mode(&home.path().join("run")), 0o700);
    })
    .await;
}

#[tokio::test]
async fn a_lockfile_that_cannot_be_read_is_named() {
    // An actively locked `daemon.lock` with a directory where `daemon.json`
    // belongs: reading `daemon.json` fails and names `daemon.json`.
    let home = TestHome::new();
    bounded(async {
        let lockfile = lockfile_path(home.path());
        std::fs::create_dir_all(&lockfile).unwrap();
        let instance_lock = home.path().join("run").join("daemon.lock");
        let lock_guard = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&instance_lock)
            .unwrap();
        lock_guard.lock_exclusive().unwrap();

        let err = within(
            "ensure_daemon",
            ensure_daemon(home.path(), daemon_bin(), VERSION),
        )
        .await
        .expect_err("the lockfile cannot be read");
        assert!(
            matches!(&err, EnsureError::Io { path, .. } if *path == lockfile),
            "{err:?}"
        );
        let text = err.to_string();
        assert!(
            text.starts_with(&format!("could not read {}: ", lockfile.display())),
            "{text}"
        );
        // The daemon binary is not what failed, and is not named.
        assert!(
            !text.contains(&daemon_bin().display().to_string()),
            "{text}"
        );
        assert!(!home.path().join("run").join("daemon.log").exists());
        drop(lock_guard);
    })
    .await;
}

#[tokio::test]
async fn a_log_that_cannot_be_opened_is_named() {
    let home = TestHome::new();
    bounded(async {
        let log = home.path().join("run").join("daemon.log");
        std::fs::create_dir_all(&log).unwrap();

        let err = within(
            "ensure_daemon",
            ensure_daemon(home.path(), daemon_bin(), VERSION),
        )
        .await
        .expect_err("the log cannot be opened");
        assert!(
            matches!(&err, EnsureError::Io { path, .. } if *path == log),
            "{err:?}"
        );
        let text = err.to_string();
        assert!(
            text.starts_with(&format!("could not open {}: ", log.display())),
            "{text}"
        );
        assert_eq!(read_lockfile(home.path()).unwrap(), None, "nothing started");
        // The home's drop reads the log, and fails on one it cannot read.
        std::fs::remove_dir(&log).unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_daemon_binary_that_cannot_be_run_is_named() {
    let home = TestHome::new();
    bounded(async {
        let missing = home.scratch().join("no-such-daemon");

        let err = within(
            "ensure_daemon",
            ensure_daemon(home.path(), &missing, VERSION),
        )
        .await
        .expect_err("there is no such program");
        assert!(
            matches!(
                &err,
                EnsureError::Io { path, source, .. }
                    if *path == missing && source.kind() == std::io::ErrorKind::NotFound
            ),
            "{err:?}"
        );
        let text = err.to_string();
        assert!(
            text.starts_with(&format!("could not start {}: ", missing.display())),
            "{text}"
        );
    })
    .await;
}

#[tokio::test]
async fn ensure_starts_over_when_the_lock_holder_has_no_lockfile() {
    // The first start loses the instance lock (exit 3) to a daemon that has
    // already removed its lockfile on the way out; a later start wins.
    let home = TestHome::new();
    bounded(async {
        let started = home.scratch().join("starts");
        let lost_once = home.scratch().join("lost-once");
        let script = shell_script(
            &home.scratch().join("daemon"),
            &format!(
                "{}\nif [ ! -e '{lost}' ]; then : > '{lost}'; exit 3; fi\nexec '{bin}' \"$@\"",
                script_starts_line(&started),
                lost = lost_once.display(),
                bin = daemon_bin().display(),
            ),
        );

        let client = within(
            "ensure_daemon",
            ensure_daemon(home.path(), &script, VERSION),
        )
        .await
        .unwrap_or_else(|e| panic!("ensure_daemon failed: {e}; log:\n{}", home.log()));
        let health = client.health().await.unwrap();
        assert_eq!(read_lockfile(home.path()).unwrap().unwrap().pid, health.pid);
        assert_eq!(starts(&started), 2);
    })
    .await;
}

#[tokio::test]
async fn a_lost_start_outwaits_a_winner_that_is_slow_to_publish_its_lockfile() {
    // The daemon that holds the instance lock writes its lockfile last, once
    // its plugins are loaded. Until then every start here loses (exit 3) and
    // finds no lockfile. Three such rounds, about a second each, used to be
    // the end; the call now has one deadline, and 3.5 s is within it.
    //
    // The winner is a daemon already running for another home: publishing
    // its lockfile here is then a copy, so the test does not also time a
    // daemon's start.
    let winner_home = TestHome::new();
    let home = TestHome::new();
    bounded(async {
        let winner = ensure(&winner_home).await.health().await.unwrap().pid;
        let started = home.scratch().join("starts");
        let script = shell_script(
            &home.scratch().join("daemon"),
            &format!("{}\nexit 3", script_starts_line(&started)),
        );
        let from = lockfile_path(winner_home.path());
        let to = lockfile_path(home.path());
        let lock_path = home.path().join("run").join("daemon.lock");
        // Both times count from the call's start, so a sleep that wakes late
        // on a busy machine never pushes the lockfile past the call's 5 s.
        let began = tokio::time::Instant::now();
        let publish = tokio::spawn({
            let to = to.clone();
            let lock_path = lock_path.clone();
            let started = started.clone();
            async move {
                tokio::time::sleep_until(began + Duration::from_millis(3500)).await;
                // A round is about a second on an idle machine and longer on a
                // busy one: wait for the second start, up to 4.5 s in all,
                // before the lockfile appears.
                let latest = began + Duration::from_millis(4500);
                while starts(&started) < 2 && tokio::time::Instant::now() < latest {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                let lock_guard = std::fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(false)
                    .open(&lock_path)
                    .unwrap();
                lock_guard.lock_exclusive().unwrap();
                // Whole, then renamed into place, as the daemon writes it.
                let whole = to.with_extension("json.tmp");
                std::fs::copy(&from, &whole).unwrap();
                std::fs::rename(&whole, &to).unwrap();
                lock_guard
            }
        });

        let client = within(
            "ensure_daemon",
            ensure_daemon(home.path(), &script, VERSION),
        )
        .await
        .unwrap_or_else(|e| panic!("ensure_daemon failed: {e}; log:\n{}", home.log()));
        let lock_guard = publish.await.unwrap();
        assert_eq!(client.health().await.unwrap().pid, winner);
        assert!(starts(&started) >= 2, "{} starts", starts(&started));
        // The copy and lock guard go before `home` is dropped, which would
        // otherwise stop the daemon it names and wait for a lockfile nobody removes.
        drop(lock_guard);
        std::fs::remove_file(&to).unwrap();
    })
    .await;
}

#[tokio::test]
async fn ensure_gives_up_at_its_deadline_when_every_start_loses() {
    let home = TestHome::new();
    bounded(async {
        let started = home.scratch().join("starts");
        let script = shell_script(
            &home.scratch().join("daemon"),
            &format!("{}\nexit 3", script_starts_line(&started)),
        );

        let began = std::time::Instant::now();
        let err = within(
            "ensure_daemon",
            ensure_daemon(home.path(), &script, VERSION),
        )
        .await
        .expect_err("no daemon ever publishes a lockfile");
        // The error says where the daemon's output is, as a path to open.
        let log = home.path().join("run").join("daemon.log");
        assert!(
            matches!(&err, EnsureError::StartTimeout { log: named } if *named == log),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!(
                "smithagentsd did not become ready in time; see {}",
                log.display()
            )
        );
        // Tried again, and for the whole 5 s. How many times is not counted:
        // a round is a second plus the time a start takes, which under a
        // loaded machine is not small.
        assert!(starts(&started) >= 2, "{} starts", starts(&started));
        assert!(
            began.elapsed() >= Duration::from_secs(5),
            "{:?}",
            began.elapsed()
        );
    })
    .await;
}

#[tokio::test]
async fn ensure_keeps_waiting_while_the_lock_holder_has_a_lockfile() {
    // Losing the instance lock while `daemon.lock` and a lockfile exist is the
    // normal path for concurrent callers: no new start, just wait for that
    // daemon to answer (this one never does).
    let home = TestHome::new();
    bounded(async {
        write_lockfile(
            &home,
            &DaemonInfo {
                pid: std::process::id(),
                port: closed_port(),
                token: "silent".into(),
                version: VERSION.into(),
                tls: None,
            },
        );
        let lock_path = home.path().join("run").join("daemon.lock");
        let lock_guard = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .unwrap();
        lock_guard.lock_exclusive().unwrap();
        let started = home.scratch().join("starts");
        let script = shell_script(
            &home.scratch().join("daemon"),
            &format!("{}\nexit 3", script_starts_line(&started)),
        );

        let began = std::time::Instant::now();
        let err = within(
            "ensure_daemon",
            ensure_daemon(home.path(), &script, VERSION),
        )
        .await
        .expect_err("the lockfile's daemon never answers");
        assert!(matches!(err, EnsureError::StartTimeout { .. }), "{err:?}");
        assert_eq!(starts(&started), 1);
        assert!(
            began.elapsed() >= Duration::from_secs(5),
            "{:?}",
            began.elapsed()
        );
        drop(lock_guard);
    })
    .await;
}

/// An HTTP server, not a daemon, that answers every request with `health`
/// as JSON and records each request head it receives.
async fn impostor(health: serde_json::Value) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let heads = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&heads);
    tokio::spawn(async move {
        let answer = response("200 OK", "application/json", &health.to_string());
        while let Ok((mut socket, _)) = listener.accept().await {
            let Some(head) = read_head(&mut socket).await else {
                continue;
            };
            seen.lock().unwrap().push(head);
            let _ = socket.write_all(answer.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (port, heads)
}

#[tokio::test]
async fn ensure_never_sends_the_token_to_a_dead_daemons_port() {
    // The lockfile's daemon is dead and another process now listens on its
    // port, answering health the way the daemon would.
    let home = TestHome::new();
    bounded(async {
        let (port, heads) = impostor(json!({
            "version": VERSION, "pid": DEAD_PID, "running_agents": 0, "ws_clients": 0,
        }))
        .await;
        let token = "secret-daemon-token";
        write_lockfile(
            &home,
            &DaemonInfo {
                pid: DEAD_PID,
                port,
                token: token.into(),
                version: VERSION.into(),
                tls: None,
            },
        );

        let health = ensure(&home).await.health().await.unwrap();
        assert_ne!(health.pid, DEAD_PID, "the impostor was accepted");
        assert_eq!(read_lockfile(home.path()).unwrap().unwrap().pid, health.pid);
        let heads = heads.lock().unwrap();
        assert!(
            heads.iter().all(|head| {
                !head.to_ascii_lowercase().contains("\r\nauthorization:") && !head.contains(token)
            }),
            "the token was sent to the impostor: {heads:?}"
        );
    })
    .await;
}

/// A locked fake daemon holding `<home>/run/daemon.lock` that verifies
/// `/v1/identify` with `HMAC-SHA256(token, nonce)` and answers `/v1/health`
/// with `health`.
async fn locked_impostor(
    home: &TestHome,
    health: serde_json::Value,
    identify_pid: u32,
    token: &str,
) -> (u16, Arc<Mutex<Vec<String>>>, std::fs::File) {
    let lock_path = home.path().join("run").join("daemon.lock");
    std::fs::create_dir_all(lock_path.parent().unwrap()).unwrap();
    let lock_guard = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .unwrap();
    lock_guard.lock_exclusive().unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let heads = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&heads);
    let token = token.to_owned();
    let health_body = health.to_string();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let Some(head) = read_head(&mut socket).await else {
                continue;
            };
            seen.lock().unwrap().push(head.clone());
            let first_line = head.lines().next().unwrap_or("");
            let target = first_line.split_whitespace().nth(1).unwrap_or("");
            let answer = if let Some(nonce) = target.strip_prefix("/v1/identify?nonce=") {
                let mut mac = Hmac::<Sha256>::new_from_slice(token.as_bytes()).unwrap();
                mac.update(nonce.as_bytes());
                let hex: String = mac
                    .finalize()
                    .into_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                let body = json!({ "pid": identify_pid, "hmac": hex }).to_string();
                response("200 OK", "application/json", &body)
            } else {
                response("200 OK", "application/json", &health_body)
            };
            let _ = socket.write_all(answer.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (port, heads, lock_guard)
}

#[tokio::test]
async fn ensure_rejects_a_daemon_reporting_another_pid() {
    // The lockfile's pid is alive (here: this test process) and proves the
    // token on `/v1/identify`, but `/v1/health` reports another pid: rejected.
    let home = TestHome::new();
    bounded(async {
        let (port, heads, lock_guard) = locked_impostor(
            &home,
            json!({
                "version": VERSION, "pid": 1, "running_agents": 0, "ws_clients": 0,
            }),
            std::process::id(),
            "token",
        )
        .await;
        write_lockfile(
            &home,
            &DaemonInfo {
                pid: std::process::id(),
                port,
                token: "token".into(),
                version: VERSION.into(),
                tls: None,
            },
        );

        // Release `daemon.lock` as soon as `/v1/health` has been probed so the
        // spawned real daemon can acquire `daemon.lock` without exiting 3.
        let heads_watch = Arc::clone(&heads);
        tokio::spawn(async move {
            let guard = lock_guard;
            loop {
                let probed_health = heads_watch
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|h| h.contains(" /v1/health "));
                if probed_health {
                    drop(guard);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });

        let health = ensure(&home).await.health().await.unwrap();
        assert_ne!(health.pid, 1, "the impostor was accepted");
        assert_ne!(health.pid, std::process::id());
        assert_eq!(read_lockfile(home.path()).unwrap().unwrap().pid, health.pid);
        // Both `/v1/identify` and `/v1/health` were probed, and `/v1/health`'s pid mismatch rejected it.
        assert!(heads
            .lock()
            .unwrap()
            .iter()
            .any(|h| h.contains("/v1/health")));
    })
    .await;
}

#[tokio::test]
async fn a_daemon_of_the_same_version_speaking_another_protocol_is_a_mismatch() {
    // Every build reports the same version, so the version cannot tell a
    // daemon built from other code. One that answers without `protocol` is
    // from before the field: protocol 0.
    for (answered, running) in [(None, 0), (Some(PROTOCOL + 1), PROTOCOL + 1)] {
        let home = TestHome::new();
        bounded(async {
            let mut health = json!({
                "version": VERSION, "pid": std::process::id(), "running_agents": 0, "ws_clients": 0,
            });
            if let Some(protocol) = answered {
                health["protocol"] = json!(protocol);
            }
            let (port, _heads, _lock_guard) =
                locked_impostor(&home, health, std::process::id(), "token").await;
            write_lockfile(
                &home,
                &DaemonInfo {
                    pid: std::process::id(),
                    port,
                    token: "token".into(),
                    version: VERSION.into(),
                    tls: None,
                },
            );

            let err = within(
                "ensure_daemon",
                ensure_daemon(home.path(), daemon_bin(), VERSION),
            )
            .await
            .expect_err("a daemon speaking another protocol must not be accepted");

            assert_eq!(
                err.to_string(),
                format!(
                    "smithagentsd {VERSION} is running with protocol {running}, \
                     but protocol {PROTOCOL} is expected"
                )
            );
            match err {
                EnsureError::ProtocolMismatch {
                    version,
                    running: found,
                    expected,
                } => {
                    assert_eq!(version, VERSION);
                    assert_eq!(found, running);
                    assert_eq!(expected, PROTOCOL);
                }
                other => panic!("expected ProtocolMismatch, got {other:?}"),
            }
            // Nothing was started in its place: the caller decides.
            assert_eq!(read_lockfile(home.path()).unwrap().unwrap().port, port);
        })
        .await;
    }
}

#[tokio::test]
async fn version_mismatch_is_reported_for_a_health_answer_without_newer_fields() {
    // A daemon of an older version answers without `instance_id` and
    // `latest_seq`; it must still be recognized, as a version mismatch.
    let home = TestHome::new();
    bounded(async {
        let (port, _heads, _lock_guard) = locked_impostor(
            &home,
            json!({
                "version": "0.0.1-old", "pid": std::process::id(), "running_agents": 0, "ws_clients": 0,
            }),
            std::process::id(),
            "token",
        )
        .await;
        write_lockfile(
            &home,
            &DaemonInfo {
                pid: std::process::id(),
                port,
                token: "token".into(),
                version: "0.0.1-old".into(),
                tls: None,
            },
        );
        let err = within(
            "ensure_daemon",
            ensure_daemon(home.path(), daemon_bin(), VERSION),
        )
        .await
        .expect_err("another version is running");
        assert!(
            matches!(&err, EnsureError::VersionMismatch { running, .. } if running == "0.0.1-old"),
            "{err:?}"
        );
    })
    .await;
}

/// A local daemon's version goes through the same rule as a remote one's
/// (1 to 64 of `0-9 A-Z a-z . + -`): one that is not a version is a daemon
/// of an unknown version. It is left alone as one of another version is,
/// and nothing of its text is in the error.
#[tokio::test]
async fn a_version_that_is_not_one_is_an_unknown_version() {
    let mebibyte = "1".repeat(1024 * 1024);
    for version in [
        mebibyte.as_str(),
        "0.0.1\u{1b}[31m",
        "0.0.1\u{202E}",
        "0.0.1\nsmithagentsd 9.9.9 protocol 99",
    ] {
        let home = TestHome::new();
        bounded(async {
            let (port, heads, _lock_guard) = locked_impostor(
                &home,
                json!({
                    "version": version, "pid": std::process::id(), "running_agents": 0,
                    "ws_clients": 0,
                }),
                std::process::id(),
                "token",
            )
            .await;
            write_lockfile(
                &home,
                &DaemonInfo {
                    pid: std::process::id(),
                    port,
                    token: "token".into(),
                    version: VERSION.into(),
                    tls: None,
                },
            );
            let err = within(
                "ensure_daemon",
                ensure_daemon(home.path(), daemon_bin(), VERSION),
            )
            .await
            .expect_err("a version that is not one is not this app's");
            assert!(
                matches!(&err, EnsureError::VersionMismatch { running, expected }
                    if running == "unknown version" && expected == VERSION),
                "{:?}",
                err.to_string().chars().take(200).collect::<String>()
            );
            let shown = format!("{err} {err:?}");
            for part in version.split('\n') {
                assert!(!shown.contains(part), "the version is in the error");
            }
            // Asked once (`/v1/identify` + `/v1/health`): nothing was started in its place.
            assert_eq!(heads.lock().unwrap().len(), 2);
        })
        .await;
    }
}

#[test]
fn a_health_answer_without_host_still_decodes() {
    // The answer of a daemon from before `host`.
    let previous = json!({
        "version": "0.1.0", "protocol": 4, "pid": 4123, "instance_id": "0123456789abcdef",
        "latest_seq": 7, "running_agents": 0, "ws_clients": 1, "git": null,
    });
    let health: Health = serde_json::from_value(previous.clone()).unwrap();
    assert_eq!(health.host, None);
    assert_eq!((health.version.as_str(), health.protocol), ("0.1.0", 4));

    let mut current = previous;
    current["host"] = json!({"os": "linux", "arch": "x86_64", "user_home": "/path/to/home"});
    let health: Health = serde_json::from_value(current.clone()).unwrap();
    assert_eq!(
        health.host,
        Some(HostInfo {
            os: "linux".into(),
            arch: "x86_64".into(),
            user_home: Some("/path/to/home".into()),
        })
    );
    current["host"]["user_home"] = json!(null);
    let health: Health = serde_json::from_value(current).unwrap();
    assert_eq!(health.host.and_then(|h| h.user_home), None);
}

/// A daemon that runs a stand-in claude: New agent is refused where the
/// program cannot run, so these tests give theirs one.
fn with_a_stand_in_claude() -> SpawnOptions {
    SpawnOptions {
        args: vec!["--claude-bin".into(), fake_claude().into()],
        ..Default::default()
    }
}

/// Waits until the check at a flagged daemon's start has ended (it publishes
/// one `programs_updated`), and answers the latest seq then: the base every
/// seq a test counts is counted from.
async fn base_after_the_start_check(client: &Client) -> u64 {
    within("the check at the start", async {
        loop {
            let status = client.programs().await.unwrap();
            // The answer can be held a moment before its event is published:
            // read the base only once the event is there.
            if status.programs[0].state != ProgramState::Unchecked {
                let seq = client.health().await.unwrap().latest_seq;
                if seq >= 1 {
                    return seq;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

#[tokio::test]
async fn restarted_daemon_rejects_a_seq_from_before_the_restart() {
    let home = TestHome::new();
    bounded(async {
        let repo_dir = home.scratch().join("repo");
        init_repo(&repo_dir);
        let client = ready(&home, &with_a_stand_in_claude()).await;
        base_after_the_start_check(&client).await;
        let base = seq_after_the_start_sign_in_check(&client, 1 + K).await;
        assert_eq!(
            base,
            1 + K,
            "the start's programs_updated and its sign-in check's two"
        );
        let repo = client
            .add_repo(&repo_dir, AddSourceControl::Git)
            .await
            .unwrap();
        client.create_agent(repo.id).await.unwrap();
        client.create_agent(repo.id).await.unwrap();
        let before = client.health().await.unwrap();
        assert_eq!(before.latest_seq, base + 2);
        // The latest seq is a valid position on this daemon.
        drop(client.events(Some(before.latest_seq)).await.unwrap());
        drop(client);

        common::stop_daemon(home.path());
        let client = ready(&home, &with_a_stand_in_claude()).await;
        base_after_the_start_check(&client).await;
        let new_base = seq_after_the_start_sign_in_check(&client, 1 + K).await;
        let after = client.health().await.unwrap();
        assert_ne!(after.pid, before.pid, "the daemon was not restarted");
        assert_ne!(after.instance_id, before.instance_id);
        assert_eq!(after.latest_seq, new_base);
        assert_eq!(new_base, 1 + K);

        // Resuming from the old daemon's seq would silently skip events.
        let err = within("events", client.events(Some(before.latest_seq)))
            .await
            .err()
            .expect("a seq from before the restart must be refused");
        let (status, code, message) = api_error(err);
        assert_eq!((status, code.as_str()), (410, "events_too_old"));
        assert!(message.contains("restarted"), "{message}");
        // Subscribing without `since` works.
        let mut events = within("events", client.events(None)).await.unwrap();
        client.create_agent(repo.id).await.unwrap();
        let next = next_event(&mut events).await.expect("stream ended");
        assert_eq!(next.seq, new_base + 1);
    })
    .await;
}

// ------------------------------------------------------------------ client

#[tokio::test]
async fn events_stream_yields_agent_created() {
    let home = TestHome::new();
    bounded(async {
        let repo_dir = home.scratch().join("repo");
        init_repo(&repo_dir);
        let client = ready(&home, &with_a_stand_in_claude()).await;
        base_after_the_start_check(&client).await;
        let base = seq_after_the_start_sign_in_check(&client, 1 + K).await;
        let repo = client
            .add_repo(&repo_dir, AddSourceControl::Git)
            .await
            .unwrap();

        let mut live = client.events(None).await.unwrap();
        let agent = client.create_agent(repo.id).await.unwrap();
        let created = next_event(&mut live).await.expect("stream ended");
        assert_eq!(created.kind, EventKind::AgentCreated(agent.clone()));

        // A later subscriber replays the retained events after `since`.
        let mut replay = client.events(Some(base)).await.unwrap();
        let replayed = next_event(&mut replay).await.expect("stream ended");
        assert_eq!(replayed, created);
    })
    .await;
}

#[tokio::test]
async fn client_covers_the_api() {
    let home = TestHome::new();
    bounded(async {
        let repo_dir = home.scratch().join("repo");
        init_repo(&repo_dir);
        let options = SpawnOptions {
            args: vec!["--claude-bin".into(), fake_claude().into()],
            env: vec![("FAKE_CLAUDE_FIXTURE".into(), claude_fixture().into())],
        };
        let client = ready(&home, &options).await;

        assert_eq!(client.list_repos().await.unwrap(), vec![]);
        let repo = client.add_repo(&repo_dir, AddSourceControl::Git).await.unwrap();
        assert_eq!(client.list_repos().await.unwrap(), vec![repo.clone()]);
        let dup = client.add_repo(&repo_dir, AddSourceControl::Git).await.unwrap_err();
        assert!(
            matches!(&dup, ClientError::Api { status: 409, code, .. } if code == "repo_exists"),
            "{dup:?}"
        );

        let agent = client.create_agent(repo.id).await.unwrap();
        assert_eq!(
            client.list_agents(false).await.unwrap(),
            vec![agent.clone()]
        );

        let mut events = client.events(None).await.unwrap();
        let sent = client.send_message(agent.id, "hello").await.unwrap();
        assert_eq!(
            (sent.agent_id, sent.role, sent.text.as_str()),
            (agent.id, Role::User, "hello")
        );
        // Wait for the fake turn to finish before reading the transcript.
        loop {
            let event = next_event(&mut events).await.expect("stream ended");
            if let EventKind::AgentUpdated(a) = &event.kind {
                if a.id == agent.id && a.state == AgentState::Done {
                    break;
                }
            }
        }
        let transcript = client.messages(agent.id, 0).await.unwrap();
        assert_eq!(transcript.first(), Some(&sent));
        assert!(
            transcript.iter().any(|m| m.role == Role::Assistant),
            "{transcript:?}"
        );
        let after = client.messages(agent.id, sent.seq).await.unwrap();
        assert_eq!(after, transcript[1..]);

        let missing = client.messages(AgentId::new(), 0).await.unwrap_err();
        assert!(
            matches!(&missing, ClientError::Api { status: 404, code, .. } if code == "agent_not_found"),
            "{missing:?}"
        );

        client.close_agent(agent.id).await.unwrap();
        assert_eq!(client.list_agents(false).await.unwrap(), vec![]);
        let all = client.list_agents(true).await.unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, agent.id);
        assert!(all[0].closed_at.is_some());

        let mut wrong = read_lockfile(home.path()).unwrap().unwrap();
        wrong.token = "0".repeat(64).into();
        let denied = Client::new(&wrong).health().await.unwrap_err();
        assert!(
            matches!(&denied, ClientError::Api { status: 401, code, .. } if code == "unauthorized"),
            "{denied:?}"
        );
        // A refused WebSocket upgrade carries the daemon's JSON error too.
        let denied = within("events", Client::new(&wrong).events(None))
            .await
            .err()
            .expect("a wrong token must not subscribe");
        assert!(
            matches!(&denied, ClientError::Api { status: 401, code, .. } if code == "unauthorized"),
            "{denied:?}"
        );
    })
    .await;
}

// ------------------------------------------------------------ stub servers

fn stub_info(port: u16) -> DaemonInfo {
    DaemonInfo {
        pid: DEAD_PID,
        port,
        token: "stub-token".into(),
        version: VERSION.into(),
        tls: None,
    }
}

/// Reads an HTTP request head; `None` if the peer goes away first.
async fn read_head(socket: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match socket.read(&mut buf).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    Some(String::from_utf8_lossy(&head).into_owned())
}

/// Serves one HTTP connection per canned response, in order; resolves to the
/// request heads it received.
async fn http_stub(responses: Vec<String>) -> (DaemonInfo, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let served = tokio::spawn(async move {
        let mut heads = Vec::new();
        for response in responses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let head = read_head(&mut socket)
                .await
                .expect("client closed before sending a request");
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
            heads.push(head);
        }
        heads
    });
    (stub_info(port), served)
}

fn response(status: &str, content_type: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn api_error(err: ClientError) -> (u16, String, String) {
    match err {
        ClientError::Api {
            status,
            code,
            message,
        } => (status, code, message),
        other => panic!("expected ClientError::Api, got {other:?}"),
    }
}

#[tokio::test]
async fn api_errors_use_the_json_body_or_fall_back_to_the_status() {
    bounded(async {
        let json = r#"{"error":"turn_in_progress","message":"a turn is already running"}"#;
        let (info, served) =
            http_stub(vec![response("409 Conflict", "application/json", json)]).await;
        let err = within("health", Client::new(&info).health())
            .await
            .unwrap_err();
        assert_eq!(
            api_error(err),
            (
                409,
                "turn_in_progress".into(),
                "a turn is already running".into()
            )
        );
        let head = served.await.unwrap().remove(0);
        assert!(head.starts_with("GET /v1/health HTTP/1.1\r\n"), "{head}");
        assert!(
            head.to_ascii_lowercase()
                .contains("\r\nauthorization: bearer stub-token\r\n"),
            "{head}"
        );

        // axum answers unknown routes, wrong methods and oversized bodies in plain text.
        let (info, _served) = http_stub(vec![response(
            "405 Method Not Allowed",
            "text/plain",
            "nope",
        )])
        .await;
        let err = within("health", Client::new(&info).health())
            .await
            .unwrap_err();
        assert_eq!(api_error(err), (405, "http_405".into(), "nope".into()));

        // JSON that is not the error shape is passed through as text too.
        let (info, _served) = http_stub(vec![response(
            "500 Internal Server Error",
            "application/json",
            r#"{"oops":1}"#,
        )])
        .await;
        let err = within("health", Client::new(&info).health())
            .await
            .unwrap_err();
        assert_eq!(
            api_error(err),
            (500, "http_500".into(), r#"{"oops":1}"#.into())
        );
    })
    .await;
}

#[tokio::test]
async fn messages_fetches_every_page() {
    bounded(async {
        let agent = AgentId::new();
        let message = |seq: u64| ChatMessage {
            id: MessageId::new(),
            agent_id: agent,
            seq,
            role: Role::User,
            text: format!("m{seq}"),
            created_at: Utc::now(),
            mode: None,
        };
        // 1000 messages is a full page, so another page is asked for.
        let first: Vec<_> = (6..1006).map(message).collect();
        let second = vec![message(1006)];
        let ok = |page: &[ChatMessage]| {
            response(
                "200 OK",
                "application/json",
                &serde_json::to_string(page).unwrap(),
            )
        };
        let (info, served) = http_stub(vec![ok(&first), ok(&second)]).await;

        let all = within("messages", Client::new(&info).messages(agent, 5))
            .await
            .unwrap();
        assert_eq!(all, [first, second].concat());
        let heads = served.await.unwrap();
        let path = format!("/v1/agents/{agent}/messages");
        assert!(
            heads[0].starts_with(&format!("GET {path}?after=5&limit=1000 HTTP/1.1\r\n")),
            "{}",
            heads[0]
        );
        assert!(
            heads[1].starts_with(&format!("GET {path}?after=1005&limit=1000 HTTP/1.1\r\n")),
            "{}",
            heads[1]
        );
    })
    .await;
}

#[tokio::test]
async fn events_too_old_is_an_api_error() {
    bounded(async {
        let json = r#"{"error":"events_too_old","message":"oldest retained seq is 9"}"#;
        let (info, served) = http_stub(vec![response("410 Gone", "application/json", json)]).await;
        let err = within("events", Client::new(&info).events(Some(7)))
            .await
            .err()
            .expect("subscribing must fail");
        assert_eq!(
            api_error(err),
            (
                410,
                "events_too_old".into(),
                "oldest retained seq is 9".into()
            )
        );
        // The token travels in the upgrade request's header, never in the URL.
        let head = served.await.unwrap().remove(0);
        assert!(
            head.starts_with("GET /v1/events?since=7 HTTP/1.1\r\n"),
            "{head}"
        );
        let lower = head.to_ascii_lowercase();
        assert!(
            lower.contains("\r\nauthorization: bearer stub-token\r\n"),
            "{head}"
        );
        assert!(lower.contains("\r\nupgrade: websocket\r\n"), "{head}");
    })
    .await;
}

fn sample_event(seq: u64) -> Event {
    Event {
        seq,
        at: Utc::now(),
        kind: EventKind::AgentClosed {
            agent_id: AgentId::new(),
        },
    }
}

/// Accepts one WebSocket connection and sends `script`, then waits for the
/// client to go away.
async fn ws_stub(script: Vec<Message>) -> DaemonInfo {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        for message in script {
            if ws.send(message).await.is_err() {
                return;
            }
        }
        while let Some(Ok(_)) = ws.next().await {}
    });
    stub_info(port)
}

#[tokio::test]
async fn lagged_close_ends_the_event_stream() {
    bounded(async {
        let event = sample_event(5);
        let info = ws_stub(vec![
            Message::text(serde_json::to_string(&event).unwrap()),
            Message::Close(Some(CloseFrame {
                code: CloseCode::Again,
                reason: "lagged".into(),
            })),
        ])
        .await;
        let mut stream = within("events", Client::new(&info).events(None))
            .await
            .unwrap();
        assert_eq!(next_event(&mut stream).await, Some(event));
        assert!(matches!(
            stream.next().await,
            Some(Err(EventStreamError::Lagged))
        ));
        assert!(stream.next().await.is_none());
    })
    .await;
}

#[tokio::test]
async fn malformed_event_ends_the_event_stream() {
    bounded(async {
        let info = ws_stub(vec![
            Message::text("not an event"),
            Message::text(serde_json::to_string(&sample_event(6)).unwrap()),
        ])
        .await;
        let mut stream = within("events", Client::new(&info).events(Some(5)))
            .await
            .unwrap();
        assert!(matches!(
            stream.next().await,
            Some(Err(EventStreamError::Decode(_)))
        ));
        assert!(stream.next().await.is_none());
    })
    .await;
}

#[tokio::test]
async fn event_of_an_unknown_type_is_skipped() {
    // A newer daemon may send kinds this client does not know yet.
    bounded(async {
        let later = sample_event(6);
        let info = ws_stub(vec![
            Message::text(
                r#"{"seq":5,"at":"2026-11-24T10:00:00Z","kind":{"type":"agent_renamed","data":{"agent_id":"x","name":"Pluto"}}}"#,
            ),
            Message::text(serde_json::to_string(&later).unwrap()),
        ])
        .await;
        let mut stream = within("events", Client::new(&info).events(None))
            .await
            .unwrap();
        assert_eq!(next_event(&mut stream).await, Some(later));
    })
    .await;
}

#[tokio::test]
async fn event_of_a_known_type_with_bad_data_ends_the_event_stream() {
    bounded(async {
        let info = ws_stub(vec![
            Message::text(
                r#"{"seq":5,"at":"2026-11-24T10:00:00Z","kind":{"type":"agent_closed","data":{"oops":1}}}"#,
            ),
            Message::text(serde_json::to_string(&sample_event(6)).unwrap()),
        ])
        .await;
        let mut stream = within("events", Client::new(&info).events(None))
            .await
            .unwrap();
        assert!(matches!(
            stream.next().await,
            Some(Err(EventStreamError::Decode(_)))
        ));
        assert!(stream.next().await.is_none());
    })
    .await;
}

#[tokio::test]
async fn concurrent_ensure_daemon_with_stale_lockfile_produces_zero_start_timeouts() {
    let home = TestHome::new();
    bounded(async {
        write_lockfile(
            &home,
            &DaemonInfo {
                pid: DEAD_PID,
                port: closed_port(),
                token: "stale".into(),
                version: VERSION.into(),
                tls: None,
            },
        );
        let tasks: Vec<_> = (0..4)
            .map(|_| {
                let path = home.path().to_path_buf();
                tokio::spawn(async move { ensure_daemon(&path, daemon_bin(), VERSION).await })
            })
            .collect();
        let mut pids = HashSet::new();
        for task in tasks {
            let client = task
                .await
                .unwrap()
                .expect("zero StartTimeout on concurrent ensure");
            let health = client.health().await.unwrap();
            pids.insert(health.pid);
        }
        assert_eq!(pids.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn impostor_without_valid_identify_hmac_receives_no_bearer_token() {
    let home = TestHome::new();
    bounded(async {
        let token = "secret-bearer-token";
        // Bad HMAC on /v1/identify while daemon.lock is held.
        let lock_path = home.path().join("run").join("daemon.lock");
        std::fs::create_dir_all(lock_path.parent().unwrap()).unwrap();
        let lock_guard = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .unwrap();
        lock_guard.lock_exclusive().unwrap();

        let (port, heads) = impostor(json!({
            "pid": std::process::id(),
            "hmac": "0".repeat(64),
        }))
        .await;
        write_lockfile(
            &home,
            &DaemonInfo {
                pid: std::process::id(),
                port,
                token: token.into(),
                version: VERSION.into(),
                tls: None,
            },
        );

        let heads_watch = Arc::clone(&heads);
        tokio::spawn(async move {
            let guard = lock_guard;
            loop {
                if !heads_watch.lock().unwrap().is_empty() {
                    drop(guard);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });

        let health = ensure(&home).await.health().await.unwrap();
        assert_ne!(health.pid, std::process::id());
        let recorded = heads.lock().unwrap();
        assert!(!recorded.is_empty(), "expected /v1/identify probe");
        assert!(
            recorded.iter().all(|h| {
                h.contains("/v1/identify?")
                    && !h.to_ascii_lowercase().contains("\r\nauthorization:")
                    && !h.contains(token)
            }),
            "impostor saw bearer token or non-identify request: {recorded:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn daemon_log_rotates_to_dot_1_when_exceeding_10_mib() {
    let home = TestHome::new();
    bounded(async {
        let log_dir = home.path().join("run");
        std::fs::create_dir_all(&log_dir).unwrap();
        let log_path = log_dir.join("daemon.log");
        let rotated_path = log_dir.join("daemon.log.1");
        let oversized = vec![b'a'; 10 * 1024 * 1024 + 64];
        std::fs::write(&log_path, &oversized).unwrap();

        let _client = ensure(&home).await;
        assert!(rotated_path.exists(), "expected daemon.log.1 rotation");
        assert_eq!(
            std::fs::metadata(&rotated_path).unwrap().len(),
            oversized.len() as u64
        );
        assert!(std::fs::metadata(&log_path).unwrap().len() < oversized.len() as u64);
    })
    .await;
}

#[tokio::test]
async fn client_with_timeouts_aborts_slow_endpoint_with_timeout_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        if let Ok((mut tcp, _)) = listener.accept().await {
            let _ = read_head(&mut tcp).await;
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    });
    let client = Client::new(&stub_info(port))
        .with_timeouts(Duration::from_millis(50), Duration::from_millis(50));
    let err = client.health().await.unwrap_err();
    assert!(err.is_timeout(), "expected Timeout error, got {err:?}");
}

#[tokio::test]
async fn client_messages_pagination_fetches_multiple_pages_and_caps_at_max_pages() {
    use smithagents_client::{MAX_MESSAGE_PAGES, MESSAGE_PAGE};

    fn make_msg(agent_id: AgentId, seq: u64) -> ChatMessage {
        ChatMessage {
            id: MessageId::new(),
            agent_id,
            seq,
            role: Role::Assistant,
            text: format!("m{seq}"),
            created_at: Utc::now(),
            mode: None,
        }
    }

    // 1. Multi-page fetch (1000 + 1000 + 5 = 2005 messages) + single messages_page.
    let agent_id = AgentId::new();
    let mut responses = Vec::new();
    for page in 0..2u64 {
        let base = page * (MESSAGE_PAGE as u64);
        let msgs: Vec<ChatMessage> = (1..=(MESSAGE_PAGE as u64))
            .map(|i| make_msg(agent_id, base + i))
            .collect();
        responses.push(response(
            "200 OK",
            "application/json",
            &serde_json::to_string(&msgs).unwrap(),
        ));
    }
    let tail: Vec<ChatMessage> = (1..=5).map(|i| make_msg(agent_id, 2000 + i)).collect();
    responses.push(response(
        "200 OK",
        "application/json",
        &serde_json::to_string(&tail).unwrap(),
    ));
    let single_page: Vec<ChatMessage> = (1..=3).map(|i| make_msg(agent_id, i)).collect();
    responses.push(response(
        "200 OK",
        "application/json",
        &serde_json::to_string(&single_page).unwrap(),
    ));

    let (info, _served) = http_stub(responses).await;
    let client = Client::new(&info);
    let all = client.messages(agent_id, 0).await.unwrap();
    assert_eq!(all.len(), 2005);
    assert_eq!(all.first().unwrap().seq, 1);
    assert_eq!(all.last().unwrap().seq, 2005);
    let one = client.messages_page(agent_id, 0, 3).await.unwrap();
    assert_eq!(one.len(), 3);

    // 2. Exceeding MAX_MESSAGE_PAGES returns ResponseTooLarge.
    let mut cap_responses = Vec::with_capacity(MAX_MESSAGE_PAGES);
    for page in 0..MAX_MESSAGE_PAGES {
        let base = (page * MESSAGE_PAGE) as u64;
        let msgs: Vec<ChatMessage> = (1..=(MESSAGE_PAGE as u64))
            .map(|i| make_msg(agent_id, base + i))
            .collect();
        cap_responses.push(response(
            "200 OK",
            "application/json",
            &serde_json::to_string(&msgs).unwrap(),
        ));
    }
    let (info_cap, _served_cap) = http_stub(cap_responses).await;
    let err = Client::new(&info_cap)
        .messages(agent_id, 0)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ClientError::ResponseTooLarge { .. }),
        "expected ResponseTooLarge at MAX_MESSAGE_PAGES cap, got {err:?}"
    );
}

#[tokio::test]
async fn ensure_daemon_rejects_mismatched_schema_hash() {
    let home = TestHome::new();
    bounded(async {
        let (port, _heads, _lock_guard) = locked_impostor(
            &home,
            json!({
                "version": VERSION,
                "protocol": smithagents_core::PROTOCOL,
                "schema_hash": "0000000000000000",
                "pid": std::process::id(),
                "running_agents": 0,
                "ws_clients": 0,
            }),
            std::process::id(),
            "token",
        )
        .await;
        write_lockfile(
            &home,
            &DaemonInfo {
                pid: std::process::id(),
                port,
                token: "token".into(),
                version: VERSION.into(),
                tls: None,
            },
        );
        let err = within(
            "ensure_daemon",
            ensure_daemon(home.path(), daemon_bin(), VERSION),
        )
        .await
        .expect_err("mismatched schema_hash must be rejected");
        assert!(
            matches!(
                &err,
                EnsureError::VersionMismatch { running, expected }
                    if running.contains("0000000000000000")
                        && expected.contains(smithagents_core::WIRE_SCHEMA_HASH)
            ),
            "{err:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn client_get_agent_fetches_single_agent() {
    let agent_id = AgentId::new();
    let agent = serde_json::json!({
        "id": agent_id,
        "name": "Mercury",
        "color": { "l": 0.65, "c": 0.15, "h": 120.0 },
        "repo_id": smithagents_core::ids::RepoId::new(),
        "worktree_path": "/tmp/repo",
        "branch": null,
        "harness_session_id": null,
        "state": "idle",
        "created_at": "2026-12-01T00:00:00Z",
        "closed_at": null
    });
    let (info, _served) = http_stub(vec![response(
        "200 OK",
        "application/json",
        &agent.to_string(),
    )])
    .await;
    let got = Client::new(&info).get_agent(agent_id).await.unwrap();
    assert_eq!(got.id, agent_id);
    assert_eq!(got.name, "Mercury");
}
