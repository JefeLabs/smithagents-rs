//! What the tests of the monitors module share: a fake `Sources`, a
//! `Watched` made from a manifest, and an item. Declared in a test file with
//! `#[path = "common/monitors.rs"] mod monitors_support;`, never in
//! `common/mod.rs`. No helper here unwraps: each fails with a message.

#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use chrono::{DateTime, Utc};
use serde_json::Value;
use smithagents_plugin_protocol::{Item, Manifest};
use smithagents_server::monitors::{Declared, Sources, Watched};
use smithagents_server::plugins::WallClock;

/// The time `watched` records as a resource's last good sync.
pub const AT: &str = "2026-12-05T08:00:00Z";

pub fn time(text: &str) -> DateTime<Utc> {
    text.parse()
        .unwrap_or_else(|e| panic!("a test time {text:?} does not parse: {e}"))
}

pub fn manifest(text: &str) -> Manifest {
    Manifest::parse(text).unwrap_or_else(|e| panic!("a test manifest does not parse: {e}"))
}

/// The resource `kind` of `manifest`, as the monitors see it: usable,
/// enabled, last synced at [`AT`], no listing under way.
pub fn watched(plugin_id: &str, manifest: &Manifest, kind: &str) -> Watched {
    let decl = manifest
        .resource(kind)
        .unwrap_or_else(|| panic!("the manifest of {plugin_id} has no resource {kind}"))
        .clone();
    Watched {
        plugin_id: plugin_id.to_owned(),
        interval_secs: decl.interval_secs,
        decl,
        usable: true,
        enabled: true,
        last_ok_at: Some(time(AT)),
        listing: false,
    }
}

/// An item with a title that is its id in capitals.
pub fn item(id: &str, fields: Value, updated: Option<&str>) -> Item {
    Item::new(id, id.to_uppercase())
        .with_fields(fields)
        .with_updated_at(updated.map(time))
}

#[derive(Default)]
struct Held {
    watched: Vec<Watched>,
    declared: Vec<Declared>,
    /// `(plugin id, resource)` to the last good sync a test set; absent is
    /// the clock's now.
    last_ok_at: HashMap<(String, String), Option<DateTime<Utc>>>,
}

/// A `Sources` a test fills. Each `Watched` it answers has `last_ok_at` at
/// the clock's now unless the test set one, so no monitor goes stale only
/// because a test moved the clock.
pub struct FakeSources {
    clock: WallClock,
    held: Mutex<Held>,
}

impl FakeSources {
    pub fn new(clock: WallClock) -> Self {
        Self {
            clock,
            held: Mutex::new(Held::default()),
        }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add(&self, watched: Watched) {
        self.held().watched.push(watched);
    }

    /// Every monitor `manifest` declares, as plugin `plugin_id`'s.
    pub fn declare_all(&self, plugin_id: &str, manifest: &Manifest) {
        let mut held = self.held();
        for decl in manifest.monitors() {
            held.declared.push(Declared {
                plugin_id: plugin_id.to_owned(),
                decl: decl.clone(),
            });
        }
    }

    pub fn set_last_ok_at(&self, plugin_id: &str, kind: &str, at: Option<DateTime<Utc>>) {
        self.held()
            .last_ok_at
            .insert((plugin_id.to_owned(), kind.to_owned()), at);
    }

    /// Whether the plugin is turned on. A plugin that is off is not usable
    /// either: this sets both, as the plugin manager reports it.
    pub fn set_enabled(&self, plugin_id: &str, enabled: bool) {
        for w in &mut self.held().watched {
            if w.plugin_id == plugin_id {
                w.enabled = enabled;
                w.usable = enabled;
            }
        }
    }

    /// Whether the plugin can run. `set_usable(.., false)` on a plugin that
    /// is on means "on but cannot run" (`no data: the plugin cannot run`);
    /// to turn a plugin off, use `set_enabled`.
    pub fn set_usable(&self, plugin_id: &str, usable: bool) {
        for w in &mut self.held().watched {
            if w.plugin_id == plugin_id {
                w.usable = usable;
            }
        }
    }

    pub fn set_listing(&self, plugin_id: &str, kind: &str, listing: bool) {
        for w in &mut self.held().watched {
            if w.plugin_id == plugin_id && w.decl.kind == kind {
                w.listing = listing;
            }
        }
    }
}

impl Sources for FakeSources {
    fn watched(&self) -> Vec<Watched> {
        let now = (self.clock)();
        let held = self.held();
        held.watched
            .iter()
            .map(|w| {
                let mut w = w.clone();
                w.last_ok_at = held
                    .last_ok_at
                    .get(&(w.plugin_id.clone(), w.decl.kind.clone()))
                    .copied()
                    .unwrap_or(Some(now));
                w
            })
            .collect()
    }

    fn declared(&self) -> Vec<Declared> {
        self.held().declared.clone()
    }
}
