//! What the monitors ask of the plugins, through a trait the plugin manager
//! implements: the manager never holds the monitors, and a test of them needs
//! no running plugin.

use chrono::{DateTime, Utc};
use smithagents_plugin_protocol::{MonitorDecl, ResourceDecl};

use crate::plugins::PluginManager;

/// One resource of one plugin, as the monitors need it. Cloned out of the
/// manager: no lock is held.
#[derive(Debug, Clone)]
pub struct Watched {
    pub plugin_id: String,
    pub decl: ResourceDecl,
    pub interval_secs: u32,
    /// Enabled, loaded and able to run.
    pub usable: bool,
    pub enabled: bool,
    pub last_ok_at: Option<DateTime<Utc>>,
    /// A listing of this resource is under way across runs
    /// (`sync.listing_id.is_some()`, kept in the cache's `resource_sync`
    /// row, so a restart mid-listing still sees it): records it has not
    /// reached yet may be missing from the cache.
    pub listing: bool,
}

/// A monitor a plugin's manifest declares. `Debug` is derived: a manifest's
/// declaration is file text, never record text, and is never logged.
#[derive(Debug, Clone)]
pub struct Declared {
    pub plugin_id: String,
    pub decl: MonitorDecl,
}

/// The plugin data the monitors read.
pub trait Sources: Send + Sync {
    /// Every resource of every plugin the daemon holds.
    fn watched(&self) -> Vec<Watched>;
    /// Every monitor a manifest declares, whatever its plugin's state.
    fn declared(&self) -> Vec<Declared>;
}

impl Sources for PluginManager {
    fn watched(&self) -> Vec<Watched> {
        self.monitor_inputs().0
    }

    fn declared(&self) -> Vec<Declared> {
        self.monitor_inputs().1
    }
}
