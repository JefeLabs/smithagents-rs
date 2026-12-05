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
//! ([`DaemonLog`]); [`Remote::check_machine`], what the machine, the
//! tools on it and a connection of its own say ([`MachineCheck`]); and
//! [`Remote::ask_running`], what a daemon that runs there says it is.
//! [`SshRemote`] does it with [`CHECK_SCRIPT`], [`START_SCRIPT`],
//! [`COPY_SCRIPT`], [`ACTIVATE_SCRIPT`], [`STOP_SCRIPT`], [`LOG_SCRIPT`],
//! [`MACHINE_SCRIPT`], [`TOOLS_SCRIPT`] and [`OWN_CONNECTION_SCRIPT`].
//! [`run_install`] puts these in order for an install, an upgrade, a
//! reinstall or a restart ([`InstallKind`]), telling each [`Step`] as it
//! goes ([`InstallEvent`]), after the check of the machine says nothing
//! stops it ([`install_stops`]).
//!
//! A [`Connector`] puts these together every time the link connects: it
//! checks, starts the daemon if it must, and points its relay at HTTPS or
//! at a port-forward ([`PathInUse`]), giving a [`Client`](crate::Client) on
//! the relay ([`Connected`]).

/// The name of the daemon's program at a bundle's top level, and in the
/// `bin` it is put in there. With `plugins_name!`, all that top level can
/// hold: the one list that the bundle's reader ([`Bundle::read`] takes
/// nothing else), the stream it is sent as ([`write_tar`]: every entry is
/// one of them or under `plugins/`, which the copy counts) and the scripts'
/// test of a folder that is SmithAgents' own (`ours!` in `scripts.rs`) all
/// read.
macro_rules! daemon_name {
    () => {
        "smithagentsd"
    };
}

/// The name of the folder of the daemon's built-in plugins at a bundle's
/// top level (see `daemon_name!`).
macro_rules! plugins_name {
    () => {
        "plugins"
    };
}

mod bundle;
mod check;
mod config;
mod connect;
mod error;
mod install;
mod machine;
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
pub use install::{
    install_stops, run_install, Asked, InstallEvent, InstallKind, Step, StepNote, Unanswered,
};
pub use machine::{
    parse_machine, parse_own_connection, parse_tools, BinFolder, BinOthers, Machine, MachineCheck,
    Tool, ToolFound, Tools,
};
pub use ops::{
    parse_activate, parse_copy, parse_log, parse_start, parse_stop, DaemonLog, Remote, SshRemote,
    FINDER_FIXED_DIRS,
};
pub use pin::{connect_pinned, PinError};
pub use relay::{Relay, RelayLimits, Upstream};
pub use scripts::{
    copy_unpack_command, extract_framed, new_nonce, ACTIVATE_SCRIPT, CHECK_SCRIPT, COPY_SCRIPT,
    LOG_SCRIPT, MACHINE_SCRIPT, OWN_CONNECTION_SCRIPT, START_SCRIPT, STOP_SCRIPT, TOOLS_SCRIPT,
};
pub use ssh::{quote, Forward, Route, Script, ShellWord, Ssh, SshOutput};
