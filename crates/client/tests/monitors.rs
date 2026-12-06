//! A daemon's monitors, alerts and records by shape through the client,
//! against the real `smithagentsd` started as the tree's helpers start one:
//! a packed WebAssembly fixture, installed under a manifest of this test's
//! that declares one monitor over its resource `items`, and a person's own
//! monitor made, read, muted, changed and deleted; the refusals a client
//! meets, each with its code of the Texts table.
//!
//! Nothing reaches the network or runs a command: the fixture's address is
//! `fixture.invalid`, and its plugin stays off.
//!
//! And a daemon that would exit after 3 idle seconds stays up while a monitor
//! is enabled, then exits once none is.

mod common;

use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use chrono::Utc;
use serde_json::json;
use smithagents_client::{AlertFilter, AlertStates, Client, ClientError, ShapeQuery, SpawnOptions};
use smithagents_core::daemon::{read_lockfile, DaemonInfo};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{MonitorKind, MonitorOrigin, MonitorTarget, NewMonitor};
use smithagents_plugins_tool::pack_fixtures_once;

use common::{chmod, daemon_bin, ensure_ready, fake_claude, no_agy_or_codex, TestHome};

const PATIENCE: Duration = Duration::from_secs(60);
/// The packed wasm fixture's entry file.
const FIXTURE_ENTRY: &str = "smithagents_plugin_fixture_wasm.wasm";
/// The monitor the fixture's manifest declares, as the daemon names it.
const DECLARED: &str = "fixture-wasm:many-items";

/// Installs the packed wasm fixture as `fixture-wasm` in `home`'s
/// `plugins/` directory, under a manifest of contract 2 with the resource
/// `items` and one monitor over it, `many-items`, a count that alerts at
/// 1000. An installed plugin starts disabled, and so does its monitor.
fn install_with_a_monitor(home: &Path) -> io::Result<()> {
    let dir = home.join("plugins").join("fixture-wasm");
    fs::create_dir_all(&dir)?;
    chmod(home, 0o700);
    chmod(&home.join("plugins"), 0o755);
    let wasm = dir.join(FIXTURE_ENTRY);
    fs::copy(
        pack_fixtures_once()
            .dir
            .join("fixture-wasm")
            .join(FIXTURE_ENTRY),
        &wasm,
    )?;
    chmod(&wasm, 0o644);
    let manifest = dir.join("plugin.toml");
    fs::write(
        &manifest,
        format!(
            "id = \"fixture-wasm\"\nname = \"Fixture\"\nversion = \"0.1.0\"\ncontract = 2\n\
             host = \"wasm\"\nentry = \"{FIXTURE_ENTRY}\"\nhosts = [\"fixture.invalid\"]\n\
             [[settings]]\nkey = \"url\"\nlabel = \"Address\"\nkind = \"text\"\nrequired = true\n\
             [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n\
             [[monitors]]\nid = \"many-items\"\nlabel = \"Many items\"\nresource = \"items\"\n\
             kind = \"count\"\nalert_at = 1000\n"
        ),
    )?;
    chmod(&manifest, 0o644);
    chmod(&dir, 0o755);
    Ok(())
}

/// A home with the fixture installed.
fn home_with_a_monitor() -> TestHome {
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap_or_else(|e| panic!("the home was not made: {e}"));
    install_with_a_monitor(home.path())
        .unwrap_or_else(|e| panic!("the fixture was not installed: {e}"));
    home
}

/// The daemon's start: every stand-in flag, and `extra` after them.
fn options(home: &Path, extra: &[&str]) -> SpawnOptions {
    let mut args = vec!["--claude-bin".into(), fake_claude().into()];
    args.extend(no_agy_or_codex(home));
    args.extend(extra.iter().map(Into::into));
    SpawnOptions {
        args,
        env: Vec::new(),
    }
}

/// A count monitor of a person's over the fixture's `items`.
fn items_count(label: &str, alert_at: u32) -> NewMonitor {
    NewMonitor {
        label: label.to_owned(),
        target: MonitorTarget::Resource {
            plugin_id: "fixture-wasm".to_owned(),
            resource: "items".to_owned(),
        },
        filter: json!({}),
        kind: MonitorKind::Count,
        level: None,
        warn_at: None,
        alert_at: Some(alert_at),
        compare: None,
        hold_secs: None,
        renotify_secs: None,
        message: None,
    }
}

/// Whether `err` is the daemon's answer `status` with `code`.
fn answered(err: &ClientError, status: u16, code: &str) -> bool {
    matches!(err, ClientError::Api { status: s, code: c, .. } if *s == status && c == code)
}

/// A client for a daemon nobody runs: a call that is refused before any
/// request never reaches it.
fn client_without_a_daemon() -> Client {
    Client::new(&DaemonInfo {
        pid: 1,
        port: 1,
        token: "unused".into(),
        version: "0".to_owned(),
        tls: None,
    })
}

#[tokio::test]
async fn an_id_that_is_no_path_segment_is_refused_before_any_request() {
    let client = client_without_a_daemon();
    let new = items_count("Any", 1);
    for odd in ["", ".", ".."] {
        let refused = [
            client.monitor(odd).await.map(drop),
            client.update_monitor(odd, &new).await.map(drop),
            client.delete_monitor(odd).await,
            client.set_monitor_enabled(odd, true).await.map(drop),
            client.mute_monitor(odd, None).await.map(drop),
            client.unmute_monitor(odd).await.map(drop),
        ];
        for (call, result) in refused.into_iter().enumerate() {
            assert!(
                matches!(result, Err(ClientError::InvalidPathSegment)),
                "call {call} with {odd:?}: {result:?}"
            );
        }
    }
}

#[tokio::test]
async fn a_persons_monitor_is_made_read_muted_changed_and_deleted() {
    let home = home_with_a_monitor();
    let client = ensure_ready(&home, daemon_bin(), &options(home.path(), &[])).await;
    let log = || home.log();

    // The plugin's own monitor is listed, off, and answers to its id.
    let declared = client
        .monitors(Some("fixture-wasm"))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    assert_eq!(
        declared.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        [DECLARED]
    );
    assert!(!declared[0].enabled, "{:?}", declared[0]);
    assert_eq!(
        declared[0].origin,
        MonitorOrigin::Plugin {
            plugin_id: "fixture-wasm".to_owned()
        }
    );
    let by_id = client.monitor(DECLARED).await.unwrap();
    assert_eq!(
        (by_id.label.as_str(), by_id.alert_at),
        ("Many items", Some(1000))
    );
    assert!(client
        .monitors(Some("no-such-plugin"))
        .await
        .unwrap()
        .is_empty());

    // A person's monitor is made on, and read back whole.
    let made = client
        .create_monitor(&items_count("Too many", 5))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    assert_eq!(
        (made.origin.clone(), made.enabled, made.label.as_str()),
        (MonitorOrigin::User, true, "Too many")
    );
    assert!(!made.id.contains(':'), "{made:?}");
    let read = client.monitor(&made.id).await.unwrap();
    assert_eq!(
        (read.id.as_str(), read.kind, read.alert_at),
        (made.id.as_str(), MonitorKind::Count, Some(5))
    );
    let everything = client.monitors(None).await.unwrap();
    assert!(everything.iter().any(|m| m.id == made.id), "{everything:?}");
    assert!(
        everything.iter().any(|m| m.id == DECLARED),
        "{everything:?}"
    );

    // Muted for ever, then until a time, then not.
    let forever = client.mute_monitor(&made.id, None).await.unwrap();
    assert_eq!((forever.muted, forever.muted_until), (true, None));
    let until = Utc::now() + chrono::Duration::hours(1);
    let timed = client.mute_monitor(&made.id, Some(until)).await.unwrap();
    assert_eq!((timed.muted, timed.muted_until.is_some()), (true, true));
    let past = client
        .mute_monitor(&made.id, Some(Utc::now() - chrono::Duration::hours(1)))
        .await
        .unwrap_err();
    assert!(answered(&past, 400, "invalid_mute"), "{past:?}");
    let unmuted = client.unmute_monitor(&made.id).await.unwrap();
    assert_eq!((unmuted.muted, unmuted.muted_until), (false, None));

    // Turned off and on.
    let off = client.set_monitor_enabled(&made.id, false).await.unwrap();
    assert!(!off.enabled, "{off:?}");
    assert_eq!(off.open_alerts, 0);
    let on = client.set_monitor_enabled(&made.id, true).await.unwrap();
    assert!(on.enabled, "{on:?}");

    // Changed: the same id, the new text.
    let mut new = items_count("Far too many", 9);
    new.warn_at = Some(3);
    let changed = client.update_monitor(&made.id, &new).await.unwrap();
    assert_eq!(
        (changed.id.as_str(), changed.label.as_str(), changed.warn_at),
        (made.id.as_str(), "Far too many", Some(3))
    );

    // Nothing is open on a daemon whose only plugin is off.
    assert!(client
        .alerts(&AlertFilter::default())
        .await
        .unwrap()
        .is_empty());
    let all = AlertFilter {
        state: Some(AlertStates::All),
        monitor: Some(made.id.clone()),
        before: Some(AlertId::new()),
        limit: Some(10),
    };
    assert!(client.alerts(&all).await.unwrap().is_empty());

    // Deleted: gone, and gone again is not found.
    client.delete_monitor(&made.id).await.unwrap();
    let gone = client.monitor(&made.id).await.unwrap_err();
    assert!(answered(&gone, 404, "monitor_not_found"), "{gone:?}");
    let again = client.delete_monitor(&made.id).await.unwrap_err();
    assert!(answered(&again, 404, "monitor_not_found"), "{again:?}");
}

#[tokio::test]
async fn the_refusals_of_monitors_alerts_and_records_carry_their_codes() {
    let home = home_with_a_monitor();
    let client = ensure_ready(&home, daemon_bin(), &options(home.path(), &[])).await;

    // Monitors: a plugin's is not edited or deleted; a body that is not a
    // monitor; an id nobody has, which `/` and `?` cannot turn into another
    // route.
    let new = items_count("Mine", 1);
    let edit = client.update_monitor(DECLARED, &new).await.unwrap_err();
    assert!(answered(&edit, 409, "monitor_not_editable"), "{edit:?}");
    let delete = client.delete_monitor(DECLARED).await.unwrap_err();
    assert!(answered(&delete, 409, "monitor_not_editable"), "{delete:?}");
    let mut each_without_a_level = items_count("Each", 1);
    each_without_a_level.kind = MonitorKind::Each;
    each_without_a_level.alert_at = None;
    let invalid = client
        .create_monitor(&each_without_a_level)
        .await
        .unwrap_err();
    assert!(answered(&invalid, 400, "invalid_monitor"), "{invalid:?}");
    for odd in [
        "no-such-monitor",
        "a/b",
        "a?b",
        "x/../fixture-wasm:many-items",
    ] {
        let missing = client.monitor(odd).await.unwrap_err();
        assert!(
            answered(&missing, 404, "monitor_not_found"),
            "{odd}: {missing:?}"
        );
        let muted = client.mute_monitor(odd, None).await.unwrap_err();
        assert!(
            answered(&muted, 404, "monitor_not_found"),
            "{odd}: {muted:?}"
        );
    }

    // Alerts: none has this id.
    let nobody = AlertId::new();
    let mute = client.mute_alert(nobody, None).await.unwrap_err();
    assert!(answered(&mute, 404, "alert_not_found"), "{mute:?}");
    let unmute = client.unmute_alert(nobody).await.unwrap_err();
    assert!(answered(&unmute, 404, "alert_not_found"), "{unmute:?}");

    // Records: no such shape, a filter that is not one, a sort that is not
    // one. A filter holding `&` and `#` reaches the daemon whole.
    let query = |shape: &str, filter: Option<serde_json::Value>, sort: Option<&str>| ShapeQuery {
        shape: shape.to_owned(),
        filter,
        sort: sort.map(str::to_owned),
        limit: None,
    };
    let shape = client
        .records_by_shape(&query("no-such-shape", None, None))
        .await
        .unwrap_err();
    assert!(answered(&shape, 400, "invalid_shape"), "{shape:?}");
    let filter = client
        .records_by_shape(&query("ticket", Some(json!({"status": "todo"})), None))
        .await
        .unwrap_err();
    assert!(answered(&filter, 400, "invalid_filter"), "{filter:?}");
    let sort = client
        .records_by_shape(&query("ticket", None, Some("status")))
        .await
        .unwrap_err();
    assert!(answered(&sort, 400, "invalid_sort"), "{sort:?}");
    let none = client
        .records_by_shape(&ShapeQuery {
            limit: Some(5),
            ..query(
                "ticket",
                Some(json!({"status": ["a&b#c"]})),
                Some("title:desc"),
            )
        })
        .await
        .unwrap();
    assert!(none.records.is_empty() && !none.more, "{none:?}");
}

/// Whether the daemon of `home` has gone: its lockfile is, which only "not
/// found" says. Read every 50 ms for at most a minute.
async fn exited(home: &TestHome) -> bool {
    let deadline = Instant::now() + PATIENCE;
    while !matches!(read_lockfile(home.path()), Ok(None)) {
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    true
}

#[tokio::test]
async fn a_daemon_with_an_enabled_monitor_does_not_exit_idle() {
    let idle = ["--idle-timeout-secs", "3"];

    // With no monitor enabled, a daemon with no client exits after its idle
    // seconds.
    let bare = home_with_a_monitor();
    let client = ensure_ready(&bare, daemon_bin(), &options(bare.path(), &idle)).await;
    client.health().await.unwrap();
    drop(client);
    assert!(
        exited(&bare).await,
        "the daemon did not exit once idle; daemon log:\n{}",
        bare.log()
    );

    // With one enabled, it is still up after twice its idle seconds, and
    // exits once it is turned off.
    let held = home_with_a_monitor();
    let client = ensure_ready(&held, daemon_bin(), &options(held.path(), &idle)).await;
    let made = client
        .create_monitor(&items_count("Held", 1))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", held.log()));
    assert!(made.enabled, "{made:?}");
    drop(client);
    tokio::time::sleep(Duration::from_secs(6)).await;
    // The daemon found again through its lockfile, never started again: a
    // daemon that had exited would leave none.
    let info = read_lockfile(held.path())
        .unwrap_or_else(|e| panic!("the lockfile was not read: {e}"))
        .unwrap_or_else(|| panic!("the daemon exited; daemon log:\n{}", held.log()));
    let client = Client::new(&info);
    assert!(
        client.health().await.is_ok(),
        "an enabled monitor keeps the daemon up; daemon log:\n{}",
        held.log()
    );
    client
        .set_monitor_enabled(&made.id, false)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", held.log()));
    drop(client);
    assert!(
        exited(&held).await,
        "the daemon did not exit once its monitor was off; daemon log:\n{}",
        held.log()
    );
}
