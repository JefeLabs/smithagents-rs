//! Resource and usage limits on the queue: the machine's CPU, memory and
//! disk space, the tokens the agent CLI's runs report per day and per week,
//! and the plan's own rate limit.
//!
//! A **limit** is a number the owner sets in the agent defaults; every limit
//! is off unless set. A **hold** is a limit crossed now: while one is on,
//! queued intents it applies to wait to start. Nothing stops, pauses or
//! slows a turn already running.
//!
//! This module reads the time through a [`WallClock`] and the machine through
//! a [`MachineProbe`], so tests decide both. The [`LimitsMonitor`] samples the
//! machine, answers the queue's [`StartGate`] and publishes the status.

pub mod clock;
pub mod monitor;
pub mod probe;
pub mod rules;
#[cfg(all(test, feature = "test-util"))]
mod tests;

use std::collections::HashSet;

use smithagents_core::agent::AgentProgram;
use smithagents_core::ids::RepoId;
use smithagents_core::limits::Hold;

#[cfg(feature = "test-util")]
pub use clock::FixedClock;
pub use clock::{day_of, first_moment, week_of, Period, SystemClock, WallClock};
pub use monitor::{LimitsMonitor, SamplerHandle, SAMPLE_EVERY};
#[cfg(feature = "test-util")]
pub use probe::ScriptedProbe;
pub use probe::{MachineProbe, SysinfoProbe};

/// What may start now: the answer both places that decide a start ask for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StartGate {
    /// Holds on every queued intent. Not empty: nothing starts.
    pub all: Vec<Hold>,
    /// Repositories whose disk is under the floor.
    pub repos: HashSet<RepoId>,
    /// Programs a plan hold keeps waiting: their queued intents take no slot.
    pub programs: HashSet<AgentProgram>,
}
