//! Hosts SmithAgents plugins.
//!
//! [`HostServices`] is the one place a plugin's network access and credentials
//! pass through: every request is checked against [`HttpPolicy`], and secrets
//! named by a request's `auth` are resolved from a [`SecretSource`] and added
//! by the host, so a plugin never sees a secret value.
//!
//! The plugin host also installs mise when an install finds none.

mod commands;
mod http;
mod icon;
mod linked;
mod mise;
mod runtime;
mod secrets;
mod services;
mod wasm;

pub use commands::version_of_file;
pub use commands::{
    check_command, find_command, install_command, CommandFinder, CommandOverride, CommandRun,
    CommandRunError, CommandState, InstallError, Installed, MissingReason, OverrideTo,
    ProviderAnswer, MISE_INSTALL_URL,
};
pub use http::HttpPolicy;
pub use linked::{LinkedRuntime, MAX_ABANDONED};
pub use mise::{
    build_target, MiseFolder, MiseInstallError, MiseInstaller, MiseRelease, Unproved, WriteReason,
    MISE_DOWNLOAD_BASE, MISE_PLACE, MISE_RELEASES, MISE_VERSION,
};
pub use runtime::{CallError, LoadError, PluginRuntime};
pub use secrets::NO_AUTO_INSTALL;
pub use secrets::PLATFORM_ENV_ALLOWLIST;
pub use secrets::{
    secret_from_argv, Secret, SecretError, SecretSource, StaticSecrets, Unresolved,
    NOTHING_CONFIGURED, NOT_RESOLVED,
};
pub use services::{
    CallCancel, CallHandle, CallPurpose, HostServices, PlannedTarget, SendHandle, ServicesError,
};
// An action's command: its output, and the masking of what it printed.
pub use commands::ActionOutput;
pub use services::mask_secrets;
// The icon check runs as the daemon loads a plugin icon file.
pub use icon::{check_svg, IconError};
pub use smithagents_core::icon::{icon_version, MAX_ICON_BYTES};
pub use wasm::{WasmEngine, WasmLimits, WasmRuntime};
