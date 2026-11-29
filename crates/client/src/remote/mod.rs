//! Reaching a daemon on another machine.
//!
//! The app reaches a remote daemon as it reaches a local one, on
//! `http://127.0.0.1:<port>` with the token: the port is a [`Relay`]'s, which
//! carries each connection to the daemon over TLS pinned to the certificate
//! the daemon made at its start ([`connect_pinned`]), or to the local end of
//! an SSH port-forward ([`Ssh::forward`]).
//!
//! What runs on the other machine runs through the system's `ssh`
//! ([`Ssh`]), with values checked before they get there ([`Destination`],
//! [`RemoteHome`], [`parse_address`], [`Script`], [`ShellWord`]).

mod config;
mod error;
mod pin;
mod relay;
mod ssh;

pub use config::{
    parse_address, Destination, HttpsListen, InvalidRemote, RemoteConfig, RemoteHome,
};
pub use error::RemoteError;
pub use pin::{connect_pinned, PinError};
pub use relay::{Relay, RelayLimits, Upstream};
pub use ssh::{quote, Forward, Route, Script, ShellWord, Ssh, SshOutput};
