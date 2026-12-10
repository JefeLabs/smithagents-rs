//! Finding plugins on disk, building a runtime for each, and running their
//! syncs; and the built-in plugins compiled into the daemon.

mod agents;
mod command_host;
mod discovery;
mod embedded;
mod hosts;
mod isolation;
mod manager;
mod settings;

pub use agents::{guard_mise_lookup, mise_install_taken_away, MISE_TAKEN_AWAY, NO_MISE_INSTALL};
pub use agents::{guard_program_lookup, AgentProvider, AGENT_PROGRAM_COMMANDS, NO_PROGRAM_LOOKUP};
pub use command_host::{guard_command_plugin_lookup, COMMAND_PLUGIN_PROGRAMS};
pub use discovery::{
    builtin_plugins_dir, discover, load_backend, Discovered, LoadedIcon, Origin, Rejected,
};
pub use embedded::{
    embedded_first, embedded_plugins, AGY_PLUGIN_ID, CLAUDE_CODE_PLUGIN_ID, CODEX_PLUGIN_ID,
    DOCKER_SANDBOXES_PLUGIN_ID, FEEDBACK_PLUGIN_ID, STRANDS_BOX_PLUGIN_ID,
};
pub use hosts::HostHolder;
pub use isolation::{
    guard_sandbox_lookup, IsolationProvider, RecordKind, WorktreeWork, SANDBOX_COMMANDS,
};
pub(crate) use manager::missing_command;
pub use manager::WallClock;
pub(crate) use manager::{clean_message, clean_text};
pub use manager::{
    CommandsChecked, ItemsRequest, LoadedPlugin, ManagerConfig, ManagerError, PluginBackend,
    PluginManager, PluginSignIn, PluginsView, Ticket,
};
