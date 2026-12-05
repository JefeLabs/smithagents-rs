//! A built-in plugin whose host is `command` is listed by running its
//! resources' commands: page by page with the cursor given back, every check
//! a sync has, `needs_setup` for a command that is missing or too old, and
//! nothing of a record, an output or a secret in the log.
//!
//! The command is a stand-in `work` that each test writes as a script into
//! its own temporary folder ([`work_standin`]) and that the manager's finder
//! searches alone: no real `work`, and no other program, is ever found or
//! run. A run is driven as `plugin_actions.rs` drives one, with `sync_now`
//! and `run_due`, never with a sleep.

mod common;
#[path = "common/work_standin.rs"]
mod work_standin;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use smithagents_core::plugin::{PluginState, ResourceItem};
use smithagents_plugin_host::{Secret, SecretError, SecretSource};
use smithagents_plugin_protocol::{Manifest, PluginId};
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{
    ItemsRequest, LoadedPlugin, ManagerConfig, ManagerError, Origin, PluginBackend, PluginManager,
};
use smithagents_server::store::Store;
use work_standin::{standin, StandIn, WORK_TOKEN};

/// The plugin `efforts`, its one command `work` and its resource `effort`.
const EFFORTS: &str = r#"
id = "efforts"
name = "Efforts"
version = "0.1.0"
contract = 1
host = "command"

[[secrets]]
key = "token"
label = "Token"

[[settings]]
key = "projects"
label = "Projects"
kind = "list"
default = []

[[commands]]
name = "work"
label = "Work"
min_version = "0.5.0"
install = { mise = "work" }
env = { WORK_TOKEN = "token" }

[[resources]]
kind = "effort"
label = "Efforts"
interval_secs = 60
[resources.command]
name = "work"
args = ["plugin", "sync", "effort", ["--cursor", "{cursor}"], ["--settings", "{settings}"]]
[[resources.fields]]
key = "area"
label = "Area"
type = "text"
[[resources.fields]]
key = "state"
label = "State"
type = "enum"
filterable = true
values = [{ value = "active", label = "Active" }, { value = "parked", label = "Parked" }]
"#;

/// The resources that misbehave, or print what must not be logged. They are
/// due at once like every resource, and run beside `effort`: a test that
/// reads what the stand-in noted of its last run takes `effort` alone.
const OTHERS: &str = r#"
[[resources]]
kind = "fail"
label = "Fail"
interval_secs = 60
[resources.command]
name = "work"
args = ["plugin", "sync", "fail"]

[[resources]]
kind = "slow"
label = "Slow"
interval_secs = 60
[resources.command]
name = "work"
args = ["plugin", "sync", "slow"]
timeout_secs = 1

[[resources]]
kind = "flood"
label = "Flood"
interval_secs = 60
[resources.command]
name = "work"
args = ["plugin", "sync", "flood"]

[[resources]]
kind = "empty"
label = "Empty"
interval_secs = 60
[resources.command]
name = "work"
args = ["plugin", "sync", "empty"]

[[resources]]
kind = "leak"
label = "Leak"
interval_secs = 60
[resources.command]
name = "work"
args = ["plugin", "sync", "leak", ["--cursor", "{cursor}"]]
"#;

/// The secrets of the plugin `efforts`: its `token` is [`WORK_TOKEN`].
struct Secrets(HashMap<(String, String), String>);

#[async_trait::async_trait]
impl SecretSource for Secrets {
    async fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Secret>, SecretError> {
        let found = self.0.get(&(plugin.to_string(), key.to_string()));
        Ok(found.map(|value| Secret::new(value.clone())))
    }
}

/// A manager of the plugin `efforts` over an in-memory store, with the
/// stand-in `work` as the only command its finder finds.
struct Efforts {
    manager: PluginManager,
    stand_in: StandIn,
}

/// The plugin with its resource `effort` alone.
async fn efforts() -> Efforts {
    started(Origin::Builtin, EFFORTS.to_owned()).await
}

/// The plugin with the resources of [`OTHERS`] too, `slow` held to one
/// second and the others with only the words of a listing and no field.
async fn efforts_and_others() -> Efforts {
    started(Origin::Builtin, format!("{EFFORTS}{OTHERS}")).await
}

async fn started(origin: Origin, manifest: String) -> Efforts {
    // The binary's one log, set before the manager can write a line.
    common::logs::logs();
    let stand_in = standin();
    let secrets = Secrets(HashMap::from([(
        ("efforts".to_owned(), "token".to_owned()),
        WORK_TOKEN.to_owned(),
    )]));
    let loaded = vec![LoadedPlugin {
        manifest: Manifest::parse(&manifest).unwrap(),
        origin,
        backend: Ok(PluginBackend::Command),
        icons: Vec::new(),
        notes: Vec::new(),
    }];
    let cfg = ManagerConfig {
        commands: stand_in.finder(),
        ..ManagerConfig::default()
    };
    let store = Store::open_in_memory().await.unwrap();
    let manager = PluginManager::start(store, EventBus::new(4096), Arc::new(secrets), loaded, cfg)
        .await
        .unwrap();
    // Every resource is due as the manager starts, and its scheduler lists
    // each one before the test has written a page: let those runs end now
    // (they fail, the stand-in having no page), so that a test reads only
    // the runs it makes.
    manager.run_due().await;
    stand_in.forget_runs();
    Efforts { manager, stand_in }
}

impl Efforts {
    /// A run of `kind` carried out, whatever it ends in.
    async fn sync(&self, kind: &str) {
        loop {
            match self.manager.sync_now("efforts", kind).await {
                Ok(()) => break,
                // A run of it goes on: let it end.
                Err(ManagerError::Busy) => self.manager.run_due().await,
                Err(e) => panic!("{e:?}"),
            }
        }
        self.manager.run_due().await;
    }

    async fn status(&self) -> smithagents_core::plugin::PluginStatus {
        self.manager.get("efforts").await.unwrap()
    }

    async fn state(&self) -> PluginState {
        self.status().await.state
    }

    async fn item_count(&self, kind: &str) -> u64 {
        self.resource(kind).await.item_count
    }

    async fn last_error(&self, kind: &str) -> Option<String> {
        self.resource(kind).await.last_error
    }

    async fn resource(&self, kind: &str) -> smithagents_core::plugin::ResourceStatus {
        let status = self.status().await;
        status
            .resources
            .into_iter()
            .find(|r| r.kind == kind)
            .unwrap()
    }

    /// Every stored record of `kind`.
    async fn stored(&self, kind: &str) -> Vec<ResourceItem> {
        let req = ItemsRequest {
            limit: 200,
            after: None,
            q: None,
            sort: None,
            filter: None,
            parent: None,
        };
        self.manager
            .items("efforts", kind, req)
            .await
            .unwrap()
            .items
    }
}

/// A record of `effort`.
fn item(id: &str, title: &str, state: &str) -> Value {
    json!({"id": id, "title": title, "url": null, "updated_at": null,
           "version": null, "fields": {"state": state}})
}

/// A page's JSON text, with every member.
fn page(items: &[Value], next: Option<&str>, done: bool, snapshot_complete: bool) -> String {
    json!({"upserts": items, "deletes": [], "next_cursor": next,
           "done": done, "snapshot_complete": snapshot_complete})
    .to_string()
}

#[tokio::test]
async fn the_harness_starts_a_command_plugin_and_its_stand_in_answers_a_listing() {
    let w = efforts().await;
    assert_eq!(w.state().await, PluginState::Ready);
    assert_eq!(w.status().await.host, "command");
    assert_eq!(w.stand_in.runs(), 0);
    // The stand-in is found as the finder finds it, and prints its page.
    let first = page(&[item("e1", "checkout", "active")], None, true, true);
    w.stand_in.page("effort", None, &first);
    assert!(w.stand_in.command_path().is_file());
}

#[tokio::test]
async fn a_resource_is_listed_page_by_page_with_the_cursor_given_back() {
    // The first page is not done and says next_cursor "p2"; "p2" is done.
    let w = efforts().await;
    let first = page(
        &[item("e1", "checkout", "active")],
        Some("p2"),
        false,
        false,
    );
    w.stand_in.page("effort", None, &first);
    let second = page(&[item("e2", "billing", "parked")], None, true, true);
    w.stand_in.page("effort", Some("p2"), &second);
    w.sync("effort").await;
    assert_eq!(w.item_count("effort").await, 2);
    // The second run's arguments: the cursor, then the settings, each one
    // argument.
    let args = w.stand_in.args().unwrap();
    assert_eq!(
        args,
        [
            "plugin",
            "sync",
            "effort",
            "--cursor",
            "p2",
            "--settings",
            r#"{"projects":[]}"#
        ]
    );
    // Run from `/`, with no SMITHAGENTS_* variable, and the secret as a
    // variable only.
    assert_eq!(w.stand_in.cwd(), PathBuf::from("/"));
    assert_eq!(w.stand_in.smithagents_vars(), "");
    assert_eq!(w.stand_in.token_seen(), WORK_TOKEN);
    assert!(!args.concat().contains(WORK_TOKEN));
    assert_eq!(w.stand_in.runs(), 2);
    assert_eq!(w.state().await, PluginState::Ready);
}

#[tokio::test]
async fn a_complete_listing_removes_what_the_next_listing_no_longer_has() {
    let w = efforts().await;
    let both = [
        item("e1", "checkout", "active"),
        item("e2", "billing", "parked"),
    ];
    w.stand_in
        .page("effort", None, &page(&both, None, true, true));
    w.sync("effort").await;
    assert_eq!(w.item_count("effort").await, 2);
    let only = [item("e1", "checkout", "active")];
    w.stand_in
        .page("effort", None, &page(&only, None, true, true));
    w.sync("effort").await;
    assert_eq!(w.item_count("effort").await, 1);
    assert_eq!(w.stored("effort").await[0].id, "e1");
}

#[tokio::test]
async fn the_settings_reach_the_command_as_json_text_and_a_line_break_in_them_refuses_the_run() {
    let w = efforts().await;
    let only = [item("e1", "checkout", "active")];
    w.stand_in
        .page("effort", None, &page(&only, None, true, true));
    w.manager
        .set_settings("efforts", json!({"projects": ["a b", "--x"]}))
        .await
        .unwrap();
    // New settings make the resource due at once.
    w.manager.run_due().await;
    let args = w.stand_in.args().unwrap();
    assert_eq!(args[args.len() - 2], "--settings");
    assert_eq!(args[args.len() - 1], r#"{"projects":["a b","--x"]}"#);
    assert_eq!(w.stand_in.runs(), 1);
    // U+2028 is a line break the command must never be given.
    w.manager
        .set_settings("efforts", json!({"projects": ["a\u{2028}b"]}))
        .await
        .unwrap();
    w.manager.run_due().await;
    assert_eq!(
        w.last_error("effort").await.as_deref(),
        Some("{settings} holds a NUL or a line break")
    );
    assert_eq!(w.stand_in.runs(), 1, "the stand-in did not run again");
}

#[tokio::test]
async fn a_missing_or_too_old_command_makes_the_plugin_needs_setup_and_a_later_install_recovers_it()
{
    let w = efforts().await;
    let only = [item("e1", "checkout", "active")];
    w.stand_in
        .page("effort", None, &page(&only, None, true, true));
    w.stand_in.remove_command();
    w.sync("effort").await;
    let PluginState::NeedsSetup { commands, message } = w.state().await else {
        panic!("{:?}", w.state().await);
    };
    assert_eq!(message, "needs Work (work): not installed");
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].name, "work");
    assert_eq!(commands[0].reason, "not installed");
    assert_eq!(
        commands[0].install.get("mise").map(String::as_str),
        Some("work")
    );
    assert_eq!(w.stand_in.runs(), 0);
    // Installed, but older than 0.5.0.
    w.stand_in.set_version("0.4.1");
    w.stand_in.install_command();
    w.sync("effort").await;
    let PluginState::NeedsSetup { commands, .. } = w.state().await else {
        panic!("{:?}", w.state().await);
    };
    assert_eq!(commands[0].reason, "older than the required version 0.5.0");
    assert_eq!(w.stand_in.runs(), 0);
    // Updated: the next check lists it, with no restart.
    w.stand_in.set_version("0.5.0");
    w.sync("effort").await;
    assert_eq!(w.state().await, PluginState::Ready);
    assert_eq!(w.item_count("effort").await, 1);
    assert_eq!(w.stand_in.runs(), 1);
}

#[tokio::test]
async fn a_failing_slow_or_flooding_command_fails_the_run_and_stores_nothing() {
    let w = efforts_and_others().await;
    for (kind, error) in [
        ("fail", "the command failed (exit status 1)"),
        ("slow", "the command did not finish in time"),
        ("flood", "the command printed more than 5 MiB"),
        ("empty", "the command printed no page"),
    ] {
        w.sync(kind).await;
        assert_eq!(w.last_error(kind).await.as_deref(), Some(error), "{kind}");
        assert_eq!(w.item_count(kind).await, 0, "{kind}");
        // A failed run is not needs_setup, and a retry is scheduled.
        assert_eq!(w.state().await, PluginState::Ready, "{kind}");
        assert!(w.resource(kind).await.next_due_at.is_some(), "{kind}");
    }
    // A page that is not JSON, and one that lacks members.
    w.stand_in.page("leak", None, "garbage-3b7e output");
    w.sync("leak").await;
    assert_eq!(
        w.last_error("leak").await.as_deref(),
        Some("the command's output is not JSON (line 1, column 1)")
    );
    w.stand_in.page("leak", None, r#"{"upserts":[]}"#);
    w.sync("leak").await;
    let error = w.last_error("leak").await.unwrap();
    assert!(
        error.starts_with("the page is not a JSON object with upserts, deletes, done"),
        "{error}"
    );
    assert_eq!(w.item_count("leak").await, 0);
}

#[tokio::test]
async fn a_cursor_the_command_could_not_be_given_is_refused_when_the_page_arrives() {
    let w = efforts().await;
    for bad in ["-x", "a\nb"] {
        let first = page(&[item("e1", "checkout", "active")], Some(bad), false, false);
        w.stand_in.page("effort", None, &first);
        w.sync("effort").await;
        assert_eq!(
            w.last_error("effort").await.as_deref(),
            Some("the page's next_cursor could not be given back to the command"),
            "{bad:?}"
        );
        assert_eq!(w.item_count("effort").await, 0);
        // The stored cursor is still none: the next run asks for the first
        // page again.
        let args = w.stand_in.args().unwrap();
        assert!(!args.contains(&"--cursor".to_owned()), "{args:?}");
    }
}

#[tokio::test]
async fn a_record_that_does_not_fit_its_declared_field_refuses_the_whole_page() {
    let w = efforts().await;
    let mut bad = item("bad-id-9c2e", "billing", "active");
    bad["fields"]["state"] = json!(7);
    let items = [item("e1", "checkout", "active"), bad];
    w.stand_in
        .page("effort", None, &page(&items, Some("p2"), false, false));
    w.sync("effort").await;
    assert_eq!(w.item_count("effort").await, 0);
    assert!(w.last_error("effort").await.is_some());
    // The page's cursor is not stored either: the next run asks again.
    w.sync("effort").await;
    let args = w.stand_in.args().unwrap();
    assert!(!args.contains(&"--cursor".to_owned()), "{args:?}");
    // The log names no record.
    let log = common::logs::logs().text();
    assert!(!log.contains("bad-id-9c2e"));
    assert!(
        !common::logs::logs()
            .lines_with(&[
                "a record does not fit its declared fields",
                "plugin=efforts"
            ])
            .is_empty(),
        "{log}"
    );
}

#[tokio::test]
async fn a_page_read_for_a_plugin_disabled_while_its_command_ran_is_not_stored() {
    let w = efforts().await;
    w.stand_in.page(
        "effort",
        None,
        &page(&[item("e1", "checkout", "active")], None, true, true),
    );
    w.stand_in.hold();
    let turn_off = async {
        // The command has started and is held open: the owner turns the
        // plugin off, then the command goes on and prints its page.
        while w.stand_in.runs() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        w.manager.set_enabled("efforts", false).await.unwrap();
        w.stand_in.release();
    };
    tokio::join!(w.sync("effort"), turn_off);
    assert_eq!(w.item_count("effort").await, 0);
    assert!(w.stored("effort").await.is_empty());
}

#[tokio::test]
async fn a_page_that_does_not_advance_ends_the_run_with_a_fixed_log_reason() {
    let w = efforts().await;
    let items = [item("e1", "checkout", "active")];
    w.stand_in
        .page("effort", None, &page(&items, Some("p2"), false, false));
    w.stand_in.page(
        "effort",
        Some("p2"),
        &page(&items, Some("p2"), false, false),
    );
    w.sync("effort").await;
    assert_eq!(
        w.last_error("effort").await.as_deref(),
        Some("the plugin did not advance its cursor")
    );
    assert!(!common::logs::logs()
        .lines_with(&["the page made no progress", "plugin=efforts"])
        .is_empty());
}

/// What a failed run of a command plugin may say in the log, one per line.
const REASONS: [&str; 16] = [
    "the plugin could not be called",
    "the command is not installed",
    "the command could not be started",
    "the command's answer was lost",
    "the command did not finish in time",
    "the command printed more than 5 MiB",
    "the command failed",
    "the command's arguments were refused",
    "the command's secret did not resolve",
    "an installed plugin's commands are not run",
    "the command's output is not a page",
    "the page made no progress",
    "a record does not fit its declared fields",
    "the page could not be kept",
    "the sync panicked",
    "the run was interrupted",
];

#[tokio::test]
async fn nothing_a_command_prints_or_is_given_reaches_the_log_or_a_record() {
    let w = efforts_and_others().await;
    // The secret as it was printed: the host masks it in the bytes.
    let plain = [
        item("leak-id-7f3a", WORK_TOKEN, "active"),
        item("leak-id-2", "checkout", "active"),
    ];
    w.stand_in
        .page("leak", None, &page(&plain, Some("c2"), false, false));
    // The secret as a JSON writer may have escaped it, in the id, the title,
    // the version, a field and the cursor, in each of its forms: `/` as
    // `\/`, `é` as `\u00e9`, and both.
    let both = r"w0rk\/5ecret-pag\u00e9-value";
    let slash = r"w0rk\/5ecret-pagé-value";
    let accent = r"w0rk/5ecret-pag\u00e9-value";
    let records: Vec<String> = [("a", both), ("b", slash), ("c", accent)]
        .iter()
        .map(|(id, form)| {
            format!(
                r#"{{"id":"id-{id}-{form}","title":"t {form}","url":null,"updated_at":null,"version":"v-{form}","fields":{{"state":"active","area":"a {form}"}}}}"#
            )
        })
        .collect();
    let escaped = format!(
        r#"{{"upserts":[{}],"deletes":["gone-{both}"],"next_cursor":"{both}","done":true,"snapshot_complete":false}}"#,
        records.join(",")
    );
    w.stand_in.page("leak", Some("c2"), &escaped);
    w.sync("leak").await;
    assert_eq!(w.last_error("leak").await, None);
    let stored = w.stored("leak").await;
    assert_eq!(stored.len(), 5);
    let titles: Vec<&str> = stored.iter().map(|i| i.title.as_str()).collect();
    assert!(titles.contains(&"[secret]"), "{titles:?}");
    assert_eq!(titles.iter().filter(|t| **t == "t [secret]").count(), 3);
    let everything = format!("{stored:?}");
    for text in ["w0rk", "5ecret", "pag\\u00e9", "pagé", WORK_TOKEN] {
        assert!(!everything.contains(text), "{text}: {everything}");
    }
    // The cursor kept is the masked one: it is what the next run is given.
    w.stand_in
        .page("leak", Some("[secret]"), "garbage-9d4c output");
    w.sync("leak").await;
    let args = w.stand_in.args().unwrap();
    assert_eq!(args, ["plugin", "sync", "leak", "--cursor", "[secret]"]);
    // Failed runs of other kinds, and a listing that fails its settings.
    w.sync("fail").await;
    w.sync("empty").await;
    w.manager
        .set_settings("efforts", json!({"projects": ["a\u{2028}b"]}))
        .await
        .unwrap();
    w.sync("effort").await;

    let logs = common::logs::logs();
    let log = logs.text();
    for text in [
        WORK_TOKEN,
        "5ecret",
        "leak-id-7f3a",
        "checkout",
        "garbage-9d4c",
        "\"projects\"",
        "a\u{2028}b",
    ] {
        assert!(!log.contains(text), "{text:?} is in the log");
    }
    // Every failed run's line names the plugin, the resource and one fixed
    // reason.
    let failed = logs.lines_with(&["a command plugin's sync failed", "plugin=efforts"]);
    assert!(failed.len() >= 3, "{failed:?}");
    for line in &failed {
        assert!(line.contains("resource="), "{line}");
        assert!(REASONS.iter().any(|reason| line.contains(reason)), "{line}");
    }
}

#[tokio::test]
async fn a_plugin_that_is_not_built_in_never_has_a_command_run() {
    let w = started(Origin::Installed, EFFORTS.to_owned()).await;
    let PluginState::LoadFailed { message } = w.state().await else {
        panic!("{:?}", w.state().await);
    };
    assert_eq!(message, "an installed plugin's commands are not run");
    assert!(matches!(
        w.manager.sync_now("efforts", "effort").await,
        Err(ManagerError::Disabled)
    ));
    w.manager.run_due().await;
    assert_eq!(w.stand_in.runs(), 0);
}

#[tokio::test]
async fn a_run_of_several_pages_asks_the_commands_version_at_most_once() {
    let w = efforts().await;
    let items = [item("e1", "checkout", "active")];
    w.stand_in
        .page("effort", None, &page(&items, Some("p2"), false, false));
    w.stand_in.page(
        "effort",
        Some("p2"),
        &page(&items, Some("p3"), false, false),
    );
    w.stand_in
        .page("effort", Some("p3"), &page(&items, None, true, true));
    w.stand_in.forget_runs();
    w.sync("effort").await;
    assert_eq!(w.stand_in.runs(), 3);
    assert_eq!(w.stand_in.version_runs(), 1);
}

#[tokio::test]
async fn a_run_stops_after_twenty_pages_and_the_next_one_goes_on() {
    let w = efforts().await;
    let items = [item("e1", "checkout", "active")];
    // 21 pages that each say there is another: c1 follows the first, and c21
    // is done.
    for n in 0..21 {
        let cursor = (n > 0).then(|| format!("c{n}"));
        let next = format!("c{}", n + 1);
        let last = n == 20;
        let json = page(&items, (!last).then_some(next.as_str()), last, last);
        w.stand_in.page("effort", cursor.as_deref(), &json);
    }
    w.sync("effort").await;
    assert_eq!(w.stand_in.runs(), 20);
    assert_eq!(w.last_error("effort").await, None);
    assert_eq!(w.state().await, PluginState::Ready);
    // The next run goes on from the cursor where the first stopped: it asks
    // for the 21st page only.
    w.sync("effort").await;
    assert_eq!(w.stand_in.runs(), 21);
    assert_eq!(w.last_error("effort").await, None);
}

#[tokio::test]
async fn a_page_whose_field_keys_are_one_once_masked_is_refused() {
    let w = efforts_and_others().await;
    // The same secret as printed (the host masks it) and as a JSON writer
    // may have escaped it (masked when the page is parsed): two keys that
    // are one once masked must not merge silently.
    let plain = "w0rk/5ecret-pagé-value";
    let escaped = r"w0rk\/5ecret-pagé-value";
    let json = format!(
        r#"{{"upserts":[{{"id":"k1","title":"t","url":null,"updated_at":null,"version":null,"fields":{{"{plain}":1,"{escaped}":2}}}}],"deletes":[],"next_cursor":null,"done":true,"snapshot_complete":true}}"#
    );
    w.stand_in.page("leak", None, &json);
    w.sync("leak").await;
    assert_eq!(
        w.last_error("leak").await.as_deref(),
        Some("the page is not valid once its secrets are masked")
    );
    assert_eq!(w.item_count("leak").await, 0);
}

#[tokio::test]
async fn a_failed_page_check_shows_a_fixed_reason_and_no_record() {
    let w = efforts().await;
    let mut bad = item("bad-id-9c2e", "billing", "active");
    bad["fields"]["state"] = json!(7);
    w.stand_in
        .page("effort", None, &page(&[bad], None, true, true));
    w.sync("effort").await;
    assert_eq!(
        w.last_error("effort").await.as_deref(),
        Some("a record does not fit its declared fields")
    );
}
