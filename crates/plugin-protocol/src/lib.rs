//! The contract between the SmithAgents daemon and its plugins.
//!
//! Plugins receive a [`SyncRequest`], reach the network only through
//! [`HostApi::http`], and answer with a [`SyncPage`]. Everything that crosses a
//! host boundary (dylib, WebAssembly, process) is one of these serialisable types.
//! Under contract 2 a plugin's code also plans an action ([`ActionRequest`]
//! in, [`ActionPlan`] out) and reads the answers to it ([`ActionOutcome`]).
//!
//! # What can change, and when
//!
//! - The types on the wire ([`SyncRequest`], [`Item`], [`SyncPage`],
//!   [`PluginError`], the HTTP types, and in contract 2 [`ActionRequest`],
//!   [`ActionPlan`] and [`ActionOutcome`]) have the shape the contract version
//!   fixes ([`CONTRACT_VERSION`]). They change only with it.
//! - What only the host side uses can grow without a new contract version:
//!   [`Manifest`] and the declarations in it ([`SecretDecl`], [`CommandDecl`],
//!   [`CommandSource`], [`SettingDecl`], [`ResourceDecl`], [`FieldDecl`],
//!   [`EnumValue`], [`ToolDecl`], [`ViewDecl`], [`SortDecl`],
//!   [`ChildrenDecl`], [`Provides`], [`SecretsRole`], [`SecretsCommand`],
//!   [`AgentRole`], [`AgentCommand`], [`ActionDecl`], [`AppliesTo`],
//!   [`InputDecl`], [`OptionsFrom`], [`ActionCommand`], [`ResourceCommand`])
//!   and what checking an item gives ([`FieldError`],
//!   [`IndexValue`]) can gain fields, and [`SettingKind`], [`FieldType`],
//!   [`Placement`], [`IconDecl`], [`PlanWindows`], the vocabulary ([`Role`], [`Shape`],
//!   [`Category`], [`Tone`]), a filter's [`Condition`], [`ManifestNote`],
//!   [`ManifestError`], [`FilterError`], [`SettingsError`] and
//!   [`ContractError`], and an action's [`Effect`], [`Scope`],
//!   [`CommandOutput`], [`InputError`] and [`ArgError`], can gain variants. They are
//!   `#[non_exhaustive]`: code outside this crate gets a manifest (or a
//!   [`Filter`]) by parsing one, and matches the enums with a wildcard arm.
//!   Where every variant needs an answer, the answer is a method here
//!   ([`ManifestError::rule`], [`SettingKind::name`], [`FieldType::name`],
//!   [`Placement::name`], [`Role::name`] and the like).
//! - [`HostApi`] is implemented by hosts. A method added to it later gets a
//!   default body, so a host written against an older build still compiles.
//!
//! The crates whose types appear in this contract are re-exported
//! ([`chrono`], [`semver`], [`serde_json`]): name those types through this
//! crate and a plugin always has the versions the contract was built with.

#![warn(missing_debug_implementations)]

mod actions;
#[cfg(feature = "dylib")]
pub mod dylib;
mod envelope;
mod fields;
mod filter;
mod manifest;
mod resource_command;
pub mod text;
mod tools;
mod types;
mod views;
mod vocabulary;
#[cfg(feature = "wasm-guest")]
#[doc(hidden)]
pub mod wasm_guest;

pub use actions::{
    ActionCommand, ActionDecl, AppliesTo, ArgError, CommandArg, CommandOutput, Effect, InputDecl,
    InputError, OptionsFrom, Scope, ACTIONS_CONTRACT, MAX_ACTIONS, MAX_COMMAND_ARGS,
    MAX_COMMAND_ARG_CHARS, MAX_COMMAND_CWD_CHARS, MAX_INPUTS_BYTES, MAX_SELECTION,
};
pub use envelope::{HostCall, HostReply, PluginCall, PluginReply};
pub use fields::{
    unix_secs, EnumValue, FieldDecl, FieldError, FieldType, IndexValue, BUILT_IN_FIELDS,
};
pub use filter::{Condition, Filter, FilterError, Span, FILTER_GRAMMAR, MAX_FILTER_BYTES};
pub use manifest::{
    AgentCommand, AgentRole, CommandDecl, CommandSource, HostMode, Manifest, ManifestError,
    ManifestNote, PlanWindows, PluginId, PluginIdError, Provides, ResourceDecl, SecretDecl,
    SecretsCommand, SecretsRole, SettingDecl, SettingKind, SettingsError, MAX_COMMAND_ENV,
    REFERENCE_PLACEHOLDER,
};
pub use resource_command::{
    is_usable_cursor, PageError, ResourceCommand, CURSOR_PLACEHOLDER, MAX_PAGE_BYTES,
    PAGE_TIMEOUT_SECS, SETTINGS_PLACEHOLDER,
};
pub use tools::{IconDecl, Placement, ToolDecl};
pub use types::{
    ActionOutcome, ActionPlan, ActionRequest, MAX_PLAN_BODY_BYTES, MAX_PLAN_DETAILS,
    MAX_PLAN_HEADERS, MAX_PLAN_HEADER_BYTES, MAX_PLAN_REQUESTS, MAX_PLAN_TEXT_BYTES,
    MAX_PLAN_URL_BYTES, MAX_SOURCE_VERSION_BYTES, NO_ACTIONS,
};
pub use types::{
    Auth, ContractError, HostApi, HttpError, HttpMethod, HttpRequest, HttpResponse, Item, LogLevel,
    Plugin, PluginError, SyncPage, SyncRequest,
};
pub use views::{ChildrenDecl, SortDecl, SortDir, ViewDecl};
pub use vocabulary::{Category, Role, Shape, Tone};
// The crates whose types appear in the contract, at the versions it uses:
// `Item::updated_at`, `Manifest::version`, `SyncRequest::settings`.
pub use {chrono, semver, serde_json};

/// The contract version this build speaks.
pub const CONTRACT_VERSION: u32 = 2;
/// The oldest contract version this build still loads.
pub const MIN_CONTRACT_VERSION: u32 = 1;
