//! The container engine (`docker`): which file is the engine's on this
//! runtime ([`lookup`]), what a check of it finds ([`check`]), and when the
//! daemon checks it ([`ContainerEngine`]).
//!
//! Nothing here runs at the daemon's start. The lookup runs nothing; a check
//! runs the engine with its own list of variables only, for at most its time,
//! in a process group of its own. No log line and no `Debug` of this module
//! holds a path, the file's name beyond `docker`, or anything the engine
//! printed.

pub mod check;
pub mod lookup;
mod service;

pub use service::{ContainerEngine, ReadyEngine};
