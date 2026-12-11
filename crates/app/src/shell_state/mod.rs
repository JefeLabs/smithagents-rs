//! Domain-sliced shell state ([`ShellServices`] + 7 domain GPUI entities +
//! [`WorkspaceMeta`] + [`ShellDispatcher`]) and the backward-compatible
//! [`ShellState`] test facade.

use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, FixedOffset};
use gpui_kit::App;
use smithagents_center_host::PixelRect;
use smithagents_core::daemon::DaemonToken;
use smithagents_core::plugin::ResourceItem;

use crate::link::LinkFailure;
use crate::views::rail::RailEntry;

pub mod chats;
pub mod domains;
pub mod facade;

pub use chats::{ChatNotice, ChatsEvent, ChatsState};
pub(crate) use domains::report_agents_center_bounds;
pub use domains::{
    AppearanceEvent, AppearanceState, ChromeEvent, ChromeState, ConnectionEvent, ConnectionState,
    HostsEvent, HostsState, IntentsState, IsolationChosen, PluginsEvent, PluginsState,
    SecretsState, ShellDispatcher, ShellServices, SignInsState, WorkspaceAgentsEvent,
    WorkspaceAgentsState, WorkspaceMeta,
};
pub use facade::{ShellEvent, ShellState};

/// How long the views wait for the daemon to answer a command (create or
/// close an agent) before they give up on it and say so.
pub const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

/// How long an `Info` status message stays in the status bar.
pub const DEFAULT_INFO_STATUS_DURATION: Duration = Duration::from_secs(5);

/// Receives the center content area's rectangle.
pub type CenterBoundsListener = Rc<dyn Fn(PixelRect, &mut App)>;

/// Answers the daemon's port and token for new web tabs, or `None` while not
/// connected.
pub type ConnectionInfoSource = Rc<dyn Fn() -> Option<(u16, DaemonToken)>>;

/// Answers the link's last connect error, or `None`.
pub type LinkFailureSource = Rc<dyn Fn() -> Option<LinkFailure>>;

/// Answers the current time, with the offset the views show times in.
pub type Clock = Rc<dyn Fn() -> DateTime<FixedOffset>>;

/// What the right dock shows: one of the rail's built-in entries, a
/// plugin's tool placed on the right, by its full id, or the selected
/// record's detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RightView {
    Entry(RailEntry),
    Tool(String),
    Record,
}

/// The record a tool's table had selected last: a copy of it as the table
/// held it, of the tool `tool_id` (its full id), the plugin `plugin_id` and
/// the resource `resource` (the children's, for a child row).
#[derive(Debug, Clone, PartialEq)]
pub struct SelectedRecord {
    pub tool_id: String,
    pub plugin_id: String,
    pub resource: String,
    pub item: ResourceItem,
}
