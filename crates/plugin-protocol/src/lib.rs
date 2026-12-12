//! The contract between the SmithAgents daemon and its plugins.
//!
//! Plugins receive a [`SyncRequest`], reach the network only through
//! [`HostApi::http`], and answer with a [`SyncPage`]. Everything that crosses a
//! host boundary (WebAssembly) is one of these serialisable types.
//! Under contract 2 a plugin's code also plans an action ([`ActionRequest`]
//! in, [`ActionPlan`] out) and reads the answers to it ([`ActionOutcome`]).
//!
//! # What can change, and when
//!
//! - The types on the wire ([`SyncRequest`], [`Item`], [`SyncPage`],
//!   [`PluginError`], the HTTP types, and in contract 2 [`ActionRequest`],
//!   [`ActionPlan`] and [`ActionOutcome`]) are re-exported from
//!   [`smithagents_plugin_sdk`] and carry `#[non_exhaustive]` so additive
//!   evolvability preserves source compatibility.
//! - What only the host side uses can grow without a new contract version:
//!   [`Manifest`] (parsed and validated via [`Manifest::parse`] /
//!   [`Manifest::parse_strict`]) and the declarations in it ([`SecretDecl`],
//!   [`CommandDecl`], [`CommandSource`], [`SettingDecl`], [`ResourceDecl`],
//!   [`FieldDecl`], [`EnumValue`], [`ToolDecl`], [`ViewDecl`], [`SortDecl`],
//!   [`ChildrenDecl`], [`Provides`], [`SecretsRole`], [`SecretsCommand`],
//!   [`AgentRole`], [`AgentCommand`], [`IsolationRole`], [`IsolationCommand`],
//!   [`HostRole`], [`HostGit`], [`PullRequestBinding`], [`SignInDecl`], [`SignInCommand`],
//!   [`ActionDecl`], [`AppliesTo`],
//!   [`InputDecl`], [`OptionsFrom`], [`ActionCommand`], [`ResourceCommand`],
//!   [`MonitorDecl`]),
//!   and what checking an item gives ([`FieldError`], [`IndexValue`]).
//! - [`HostApi`] is implemented by hosts. A method added to it later gets a
//!   default body, so a host written against an older build still compiles.
//!
//! The crates whose types appear in this contract are re-exported
//! ([`chrono`], [`semver`], [`serde_json`]): name those types through this
//! crate and a plugin always has the versions the contract was built with.

#![warn(missing_debug_implementations)]

mod actions;
mod fields;
mod filter;
mod hosts;
mod manifest;
mod monitors;
mod overrides;
mod resource_command;
mod tools;
mod views;
mod vocabulary;

pub use actions::{
    ActionCommand, ActionDecl, AppliesTo, ArgError, CommandArg, CommandOutput, Effect, InputDecl,
    InputError, OptionsFrom, Scope, ACTIONS_CONTRACT, MAX_ACTIONS, MAX_COMMAND_ARGS,
    MAX_COMMAND_ARG_CHARS, MAX_COMMAND_CWD_CHARS, MAX_INPUTS_BYTES, MAX_SELECTION,
};
pub use fields::{
    unix_secs, EnumValue, FieldDecl, FieldError, FieldType, IndexValue, BUILT_IN_FIELDS,
};
pub use filter::{Condition, Filter, FilterError, Span, FILTER_GRAMMAR, MAX_FILTER_BYTES};
pub use hosts::{
    is_host_name, HostGit, HostRole, PullRequestBinding, MAX_COMPARE_CHARS, MAX_GIT_USER_CHARS,
    MAX_HOSTS, MAX_HOST_CHARS,
};
pub use manifest::{
    host_matches, is_plain_word, normalise_host, normalise_host_pattern, AgentCommand, AgentRole,
    CommandDecl, CommandSource, HostMode, IsolationCommand, IsolationRole, Manifest, ManifestError,
    ManifestNote, PlanWindows, PluginId, PluginIdError, Provides, ResourceDecl, SecretDecl,
    SecretsCommand, SecretsRole, SettingDecl, SettingKind, SettingsError, SignInCommand,
    SignInDecl, SyncPostDecl, MAX_COMMAND_ENV, MAX_ISOLATION_WORDS, MODE_WORDS,
    REFERENCE_PLACEHOLDER,
};
pub use monitors::{
    check_rules, filter_shows_as_text, message_keys, render_message, AlertLevel, CheckedRules,
    Compare, MonitorDecl, MonitorKind, RuleError, Rules, COUNT_KEY, MAX_MESSAGE_TEMPLATE_CHARS,
    MAX_MONITORS_PER_PLUGIN, MESSAGE_BUILT_INS,
};
pub use overrides::{
    split_schema, stored_schema, FieldOverride, OverrideError, Overrides, ResourceOverrides,
    ValueOverride,
};
pub use resource_command::{
    is_usable_cursor, parse_command_page, PageError, ResourceCommand, SyncPageCommandExt,
    CURSOR_PLACEHOLDER, MAX_PAGE_BYTES, PAGE_TIMEOUT_SECS, SETTINGS_PLACEHOLDER,
};
pub use semver;
pub use smithagents_plugin_sdk::*;
pub use tools::{IconDecl, Placement, ToolDecl};
pub use views::{ChildrenDecl, SortDecl, SortDir, ViewDecl};
pub use vocabulary::{Category, Role, Shape, Tone};
