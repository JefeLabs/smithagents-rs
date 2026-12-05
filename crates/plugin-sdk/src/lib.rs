//! The guest and wire contract between the SmithAgents daemon and its plugins.
//!
//! Plugins receive a [`SyncRequest`], reach the network only through
//! [`HostApi::http`], and answer with a [`SyncPage`]. Everything that crosses a
//! host boundary (WebAssembly) is one of these serialisable types.
//! Under contract 2 a plugin's code also plans an action ([`ActionRequest`]
//! in, [`ActionPlan`] out) and reads the answers to it ([`ActionOutcome`]).
//!
//! The crates whose types appear in this contract are re-exported
//! ([`chrono`], [`serde_json`]): name those types through this crate (or
//! `smithagents-plugin-protocol` on the host) so a plugin always has the
//! versions the contract was built with.

#![warn(missing_debug_implementations)]

pub mod text;
mod types;
#[cfg(feature = "wasm-guest")]
#[doc(hidden)]
pub mod wasm_guest;

pub use types::{
    is_blank_text, is_web_url, ActionOutcome, ActionPlan, ActionRequest, Auth, ContractError,
    HeaderAuth, HostApi, HttpError, HttpMethod, HttpRequest, HttpResponse, Item, LogLevel, Plugin,
    PluginError, SyncPage, SyncRequest, MAX_BATCH_REQUESTS, MAX_CURSOR_BYTES, MAX_FIELDS_BYTES,
    MAX_HEADER_AUTH, MAX_ID_BYTES, MAX_PAGE_ITEMS, MAX_PLAN_BODY_BYTES, MAX_PLAN_DETAILS,
    MAX_PLAN_HEADERS, MAX_PLAN_HEADER_BYTES, MAX_PLAN_REQUESTS, MAX_PLAN_TEXT_BYTES,
    MAX_PLAN_URL_BYTES, MAX_SOURCE_VERSION_BYTES, MAX_TITLE_CHARS, MAX_URL_BYTES,
    MAX_VERSION_BYTES, NO_ACTIONS,
};
pub use {chrono, serde_json};

/// The contract version this build speaks.
pub const CONTRACT_VERSION: u32 = 3;
/// The oldest contract version this build still loads.
pub const MIN_CONTRACT_VERSION: u32 = 1;
