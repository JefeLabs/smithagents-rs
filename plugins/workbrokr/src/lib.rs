//! The workbrokr plugin: a plugin whose host is `command`. It has no code;
//! the daemon lists its efforts and leases by running `work plugin sync`,
//! and runs `work finish` and `work retire` for its two actions. This crate
//! holds its manifest so that the packer and the daemon's tests can read it.

/// The plugin's manifest, `plugin.toml`.
pub const MANIFEST: &str = include_str!("../plugin.toml");

/// The manifest's `id`.
pub const PLUGIN_ID: &str = "workbrokr";

/// The one command the plugin declares: workbrokr's `work`.
pub const COMMAND: &str = "work";
