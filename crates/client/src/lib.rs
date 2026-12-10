//! Typed client for the SmithAgents daemon, and find-or-start.
//!
//! [`ensure_daemon`] finds the daemon for a home directory through its
//! lockfile, starting one when none is running, and returns a [`Client`] for it.
//! [`remote`] reaches a daemon on another machine through a relay on loopback.

mod api;
mod ensure;
mod error;
pub mod remote;

pub use api::{
    AlertFilter, AlertStates, Client, EventStream, FeedbackFile, Health, PluginItemsParams,
    ReplyChunk, ReplyStream, ShapeQuery, ICON_TIMEOUT, LONG_OP_TOTAL_TIMEOUT, MAX_ANSWER_BYTES,
    MAX_MESSAGE_PAGES, MESSAGE_PAGE, MUTATION_TIMEOUT, READ_TIMEOUT, REPLY_SILENCE,
};
pub use ensure::{ensure_daemon, ensure_daemon_with, EnsureError, SpawnOptions, UNKNOWN_VERSION};
pub use error::{ClientError, EventStreamError};
