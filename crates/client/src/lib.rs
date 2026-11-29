//! Typed client for the SmithAgents daemon, and find-or-start.
//!
//! [`ensure_daemon`] finds the daemon for a home directory through its
//! lockfile, starting one when none is running, and returns a [`Client`] for it.
//! [`remote`] reaches a daemon on another machine through a relay on loopback.

mod api;
mod ensure;
pub mod remote;

pub use api::{Client, ClientError, FeedbackFile, Health, PluginItemsParams};
pub use ensure::{ensure_daemon, ensure_daemon_with, EnsureError, SpawnOptions, UNKNOWN_VERSION};
