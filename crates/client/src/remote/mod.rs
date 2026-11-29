//! Reaching a daemon on another machine.
//!
//! The app reaches a remote daemon as it reaches a local one, on
//! `http://127.0.0.1:<port>` with the token: the port is a [`Relay`]'s, which
//! carries each connection to the daemon over TLS pinned to the certificate
//! the daemon made at its start ([`connect_pinned`]), or to the local end of
//! an SSH port-forward.

mod pin;
mod relay;

pub use pin::{connect_pinned, PinError};
pub use relay::{Relay, RelayLimits, Upstream};
