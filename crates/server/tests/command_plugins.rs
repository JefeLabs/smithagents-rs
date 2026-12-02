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
use std::sync::Arc;

use serde_json::{json, Value};
use smithagents_core::plugin::{PluginState, ResourceItem};
use smithagents_plugin_host::{Secret, SecretError, SecretSource};
use smithagents_plugin_protocol::{Manifest, PluginId};
use smithagents_server::events::EventBus;
use smithagents_server::plugins::{
    CommandHost, ItemsRequest, LoadedPlugin, ManagerConfig, ManagerError, Origin, PluginManager,
};
use smithagents_server::store::Store;
use work_standin::{standin, StandIn, WORK_TOKEN};

/// The plugin `efforts`, its one command `work` and its resources. Each
/// resource but `effort` has only the three words of a listing and no
/// field; `slow` is held to one second.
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

async fn efforts() -> Efforts {
    efforts_of(Origin::Builtin).await
}

async fn efforts_of(origin: Origin) -> Efforts {
    // The binary's one log, set before the manager can write a line.
    common::logs::logs();
    let stand_in = standin();
    let secrets = Secrets(HashMap::from([(
        ("efforts".to_owned(), "token".to_owned()),
        WORK_TOKEN.to_owned(),
    )]));
    let loaded = vec![LoadedPlugin {
        manifest: Manifest::parse(EFFORTS).unwrap(),
        origin,
        runtime: Ok(CommandHost::runtime()),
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
