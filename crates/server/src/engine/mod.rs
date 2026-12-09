//! The container engine (`docker`): which file is the engine's on this
//! runtime ([`lookup`]), what a check of it finds ([`check`]), and when the
//! daemon checks it ([`ContainerEngine`]).
//!
//! No check runs at the daemon's start: only the sweep of what a crash left
//! (and only when the engine is wanted). The lookup runs nothing; a check
//! runs the engine with its own list of variables only, for at most its time,
//! in a process group of its own. No log line and no `Debug` of this module
//! holds a path, the file's name beyond `docker`, or anything the engine
//! printed.

pub mod call;
pub mod check;
pub mod container;
pub mod guard;
pub mod image;
pub mod lookup;
mod service;

/// The environment variable that, when exactly `1`, keeps the daemon from
/// finding the container engine anywhere but where `--docker-bin` gives it.
/// Unset, `0`, empty and anything else leave the lookup as it is. The
/// repository's `.cargo/config.toml` sets it to `1` for every program cargo
/// runs, as it does [`crate::plugins::NO_PROGRAM_LOOKUP`].
pub const NO_ENGINE_LOOKUP: &str = "SMITHAGENTS_NO_ENGINE_LOOKUP";

pub use service::{
    sweep_after_read, sweep_at_start, BuildEnd, BuildTicket, ContainerEngine, ReadyEngine,
    SweepFailed, SweepGate, Swept,
};
