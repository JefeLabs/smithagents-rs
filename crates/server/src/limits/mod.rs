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
//! a [`MachineProbe`], so tests decide both.

pub mod clock;
pub mod probe;

#[cfg(feature = "test-util")]
pub use clock::FixedClock;
pub use clock::{day_of, first_moment, week_of, Period, SystemClock, WallClock};
#[cfg(feature = "test-util")]
pub use probe::ScriptedProbe;
pub use probe::{MachineProbe, SysinfoProbe};
