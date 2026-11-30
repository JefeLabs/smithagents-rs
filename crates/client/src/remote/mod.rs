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
//! [`RemoteHome`], [`parse_address`], [`Script`], [`ShellWord`]). A
//! [`Remote`] is what the app does there: [`Remote::check`] what the machine
//! has ([`CheckReport`]), [`Remote::start`] its daemon, and reach it;
//! [`Remote::copy`] a [`Bundle`] there, [`Remote::activate`] the copy,
//! [`Remote::stop`] the daemon and read the end of its [`Remote::log`]
//! ([`DaemonLog`]). [`SshRemote`] does it with [`CHECK_SCRIPT`],
//! [`START_SCRIPT`], [`COPY_SCRIPT`], [`ACTIVATE_SCRIPT`], [`STOP_SCRIPT`]
//! and [`LOG_SCRIPT`].
//!
//! A [`Connector`] puts these together every time the link connects: it
//! checks, starts the daemon if it must, and points its relay at HTTPS or
//! at a port-forward ([`PathInUse`]), giving a [`Client`](crate::Client) on
//! the relay ([`Connected`]).

mod bundle;
mod check;
mod config;
mod connect;
mod error;
mod ops;
mod pin;
mod relay;
mod scripts;
mod ssh;

pub use bundle::{
    megabytes, tar_len, write_tar, Bundle, BundleError, BundleFile, BundleRoots, OwnDaemon,
};
pub use check::{parse_check, version_order, CheckReport, DaemonFound, VersionOrder};
pub use config::{
    parse_address, Destination, HttpsListen, InvalidRemote, RemoteConfig, RemoteHome,
};
pub use connect::{ConnectLimits, Connected, Connector, ForwardReason, PathInUse};
pub use error::RemoteError;
pub use ops::{DaemonLog, Remote, SshRemote};
pub use pin::{connect_pinned, PinError};
pub use relay::{Relay, RelayLimits, Upstream};
pub use scripts::{
    ACTIVATE_SCRIPT, CHECK_SCRIPT, COPY_SCRIPT, LOG_SCRIPT, START_SCRIPT, STOP_SCRIPT,
};
pub use ssh::{quote, Forward, Route, Script, ShellWord, Ssh, SshOutput};
