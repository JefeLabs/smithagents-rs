//! Shared OpenSSH CLI option constants used by `smithagents-client` and `fake-ssh`.
//!
//! Keeping these in one zero-dependency crate guarantees that option lists
//! (`ControlMaster=no`, `ControlPersist=no`, `ClearAllForwardings=yes`, etc.)
//! stay synchronized between production SSH invocations and the test fake.

/// Base `-o` option values present on every SSH call (commands and port-forwards).
///
/// `ControlMaster=no` and `ControlPersist=no` prevent `ssh` from spawning a
/// persistent master inside `smithagents`'s process group while still permitting
/// reuse of an owner's existing ControlMaster unless `ControlPath=none` is added.
pub const BASE_OPTION_VALUES: [&str; 6] = [
    "BatchMode=yes",
    "ConnectTimeout=10",
    "ServerAliveInterval=15",
    "ServerAliveCountMax=3",
    "ControlMaster=no",
    "ControlPersist=no",
];

/// CLI arguments for every SSH call except `ssh -G`, before `-p`.
pub const OPTIONS: [&str; 13] = [
    "-T",
    "-o",
    "BatchMode=yes",
    "-o",
    "ConnectTimeout=10",
    "-o",
    "ServerAliveInterval=15",
    "-o",
    "ServerAliveCountMax=3",
    "-o",
    "ControlMaster=no",
    "-o",
    "ControlPersist=no",
];

/// `-o` option values required on commands (`ClearAllForwardings=yes`).
pub const COMMAND_ONLY_VALUES: [&str; 1] = ["ClearAllForwardings=yes"];

/// CLI arguments added to [`OPTIONS`] for remote command calls.
pub const RUN_OPTIONS: [&str; 2] = ["-o", "ClearAllForwardings=yes"];

/// `-o` option values optional on commands (`Compression=yes` for stdin streaming).
pub const COMMAND_MAY_VALUES: [&str; 1] = ["Compression=yes"];

/// CLI arguments added to [`RUN_OPTIONS`] when streaming stdin (e.g. bundle tar).
pub const INPUT_OPTIONS: [&str; 2] = ["-o", "Compression=yes"];

/// `-o` option values required on port-forwards (`ExitOnForwardFailure=yes`, `StreamLocalBindMask=0177`).
pub const FORWARD_ONLY_VALUES: [&str; 2] = ["ExitOnForwardFailure=yes", "StreamLocalBindMask=0177"];

/// `-o` option values that force an isolated SSH connection (`ControlPath=none`).
pub const OWN_CONNECTION_VALUES: [&str; 1] = ["ControlPath=none"];

/// CLI arguments added to [`RUN_OPTIONS`] for a command on its own connection.
pub const OWN_CONNECTION_OPTIONS: [&str; 2] = ["-o", "ControlPath=none"];

/// CLI arguments added to [`OPTIONS`] for an SSH port-forward (`-L`).
pub const FORWARD_OPTIONS: [&str; 7] = [
    "-N",
    "-o",
    "ExitOnForwardFailure=yes",
    "-o",
    "StreamLocalBindMask=0177",
    "-o",
    "ControlPath=none",
];

/// Every `-o` option value accepted by `fake-ssh`.
pub const KNOWN_OPTIONS: [&str; 10] = [
    "BatchMode=yes",
    "ConnectTimeout=10",
    "ServerAliveInterval=15",
    "ServerAliveCountMax=3",
    "ControlMaster=no",
    "ControlPersist=no",
    "ExitOnForwardFailure=yes",
    "StreamLocalBindMask=0177",
    "ControlPath=none",
    "ClearAllForwardings=yes",
];

/// Full list of `-o` option values accepted on commands (including `Compression=yes`).
pub const ALL_KNOWN_OPTIONS: [&str; 11] = [
    "BatchMode=yes",
    "ConnectTimeout=10",
    "ServerAliveInterval=15",
    "ServerAliveCountMax=3",
    "ControlMaster=no",
    "ControlPersist=no",
    "ExitOnForwardFailure=yes",
    "StreamLocalBindMask=0177",
    "ControlPath=none",
    "ClearAllForwardings=yes",
    "Compression=yes",
];
