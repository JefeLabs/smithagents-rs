//! What the rail and a tool's pane say of the plugins' tools, from the
//! shell's model: the rail's entries ([`rail_tools`]), where a tool opens
//! ([`placement`]), the mark a plugin that is not ready puts on its tools
//! ([`state_mark`]), and the sentences its pane shows
//! ([`plugin_state_text`], [`sync_error_text`]).
//!
//! Everything a plugin says is drawn as text the app does not control: a
//! tool's label, a plugin's name, the message in its state and a resource's
//! last error. Each is shown on one line, with every control character, line
//! or paragraph separator and bidirectional mark, override or isolate made a
//! space, so none can start a line of its own or reorder or hide the app's
//! words around it, and each is cut to a bound ([`MAX_SHOWN_LABEL_CHARS`],
//! [`MAX_SHOWN_MESSAGE_CHARS`]). The daemon already holds a manifest's label
//! and name to the first bound and cleans a message to 1 KiB; the app does
//! not count on it.

use gpui_kit::ElementId;
use smithagents_core::plugin::{PluginState, ResourceStatus, ToolInfo};

use crate::model::ShellModel;
use crate::plugins_model::PluginsModel;
use crate::tool_icons::{IconCache, ToolIcon};

/// The most characters of a tool's label or a plugin's name shown: the
/// daemon's own limit on a manifest's labels.
pub const MAX_SHOWN_LABEL_CHARS: usize = 128;
/// The most characters of a plugin's message or a resource's last error
/// shown.
pub const MAX_SHOWN_MESSAGE_CHARS: usize = 1024;

/// What a cut text ends with.
const ELLIPSIS: char = '…';

/// Where a tool's view opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// The bottom pane, under the center and the right pane.
    Bottom,
    /// The right dock, in place of the rail's built-in panes.
    Right,
}

/// `right` is Right; anything else Bottom (a place a later daemon knows
/// opens where most tools do).
pub fn placement(tool: &ToolInfo) -> Placement {
    if tool.placement == "right" {
        Placement::Right
    } else {
        Placement::Bottom
    }
}

/// One tool's button on the rail.
#[derive(Debug, Clone, PartialEq)]
pub struct RailToolVm {
    /// The tool's full id, `<plugin>:<tool>`.
    pub id: String,
    /// The label as shown: one line, at most [`MAX_SHOWN_LABEL_CHARS`].
    pub label: String,
    pub icon: ToolIcon,
    /// The token of the dot its plugin's state puts on it ([`state_mark`]),
    /// none for a plugin never set up.
    pub mark: Option<&'static str>,
    /// Its pane is on screen.
    pub selected: bool,
}

impl RailToolVm {
    /// The tooltip and accessible name: the label, or `<label> (needs
    /// attention)` while the button is marked.
    pub fn accessible_label(&self) -> String {
        match self.mark {
            Some(_) => format!("{} (needs attention)", self.label),
            None => self.label.clone(),
        }
    }
}

/// The model's tools in its order (the daemon's); `shown` the ids whose
/// pane is on screen. A tool listed twice gets one button, the first.
pub fn rail_tools(model: &ShellModel, icons: &IconCache, shown: &[String]) -> Vec<RailToolVm> {
    let plugins = model.plugins();
    let mut seen = std::collections::HashSet::new();
    plugins
        .tools()
        .iter()
        .filter(|tool| seen.insert(tool.id.as_str()))
        .map(|tool| RailToolVm {
            id: tool.id.clone(),
            label: tool_label(tool),
            icon: icons.icon(tool),
            mark: tool_mark(tool, plugins),
            selected: shown.contains(&tool.id),
        })
        .collect()
}

/// The mark on a tool's button: its plugin's state's ([`state_mark`]),
/// except for a plugin that needs settings while none of its resources has
/// ever synced (or the model does not hold the plugin). That one was never
/// set up, as the GitHub plugin that ships enabled is on a new home: nothing
/// went wrong, so its tools carry no mark, and the pane still says what it
/// needs. One that worked and then lost its settings keeps the mark.
fn tool_mark(tool: &ToolInfo, plugins: &PluginsModel) -> Option<&'static str> {
    let never_set_up = matches!(tool.state, PluginState::NeedsSettings { .. })
        && plugins.plugin(&tool.plugin_id).is_none_or(|plugin| {
            plugin
                .resources
                .iter()
                .all(|resource| resource.last_ok_at.is_none())
        });
    if never_set_up {
        None
    } else {
        state_mark(&tool.state)
    }
}

/// The tool's label as shown (one line, cut); its id when nothing of the
/// label is left.
pub(crate) fn tool_label(tool: &ToolInfo) -> String {
    match shown_text(&tool.label, MAX_SHOWN_LABEL_CHARS) {
        label if label.is_empty() => shown_text(&tool.id, MAX_SHOWN_LABEL_CHARS),
        label => label,
    }
}

/// The token of the dot a plugin's state puts on its tools: `status-warn`
/// while it needs the user (sign-in, settings, a command), `status-error`
/// once it has stopped or did not load. A ready plugin, and one the user
/// turned off, has none.
pub fn state_mark(state: &PluginState) -> Option<&'static str> {
    match state {
        PluginState::NeedsAuth { .. }
        | PluginState::NeedsSettings { .. }
        | PluginState::NeedsSetup { .. } => Some("status-warn"),
        PluginState::Failed { .. } | PluginState::LoadFailed { .. } => Some("status-error"),
        PluginState::Ready | PluginState::Disabled => None,
    }
}

/// What a tool's pane says of its plugin while it is not ready, with the
/// daemon's message (which says what to run) on one line; `None` while it is
/// ready. `plugin_name` is the plugin's name, else its id.
///
/// The daemon needs auth for one of two reasons: a secret did not resolve
/// (`missing` names it, and the message is the secrets service's, one
/// `<key>: <why>` for each), or the plugin's own call was refused (`missing`
/// is empty, and the message is the plugin's).
pub fn plugin_state_text(plugin_name: &str, state: &PluginState) -> Option<String> {
    let name = shown_text(plugin_name, MAX_SHOWN_LABEL_CHARS);
    let message = |message: &str| shown_text(message, MAX_SHOWN_MESSAGE_CHARS);
    let text = match state {
        PluginState::Ready => return None,
        PluginState::Disabled => format!("{name} is turned off."),
        PluginState::NeedsAuth {
            missing,
            message: m,
        } if !missing.is_empty() => {
            format!("{name} is waiting for a secret. {}", message(m))
        }
        PluginState::NeedsAuth { message: m, .. } => {
            format!("{name} could not sign in: {}", message(m))
        }
        PluginState::NeedsSettings { message: m } => format!(
            "{name} needs settings: {} Plugins are configured through the daemon's API until \
             the app has a screen for it.",
            message(m)
        ),
        PluginState::NeedsSetup { message: m, .. } => {
            format!("{name} cannot start: {}", message(m))
        }
        PluginState::Failed { message: m } => format!("{name} has stopped: {}", message(m)),
        PluginState::LoadFailed { message: m } => format!("{name} did not load: {}", message(m)),
    };
    Some(text.trim_end().to_owned())
}

/// What a tool's pane says when its resource's last sync failed; `None`
/// when it did not.
pub fn sync_error_text(resource: &ResourceStatus) -> Option<String> {
    let error = resource.last_error.as_deref()?;
    let text = format!(
        "The last sync failed: {}",
        shown_text(error, MAX_SHOWN_MESSAGE_CHARS)
    );
    Some(text.trim_end().to_owned())
}

/// `rail-tool-<full id>`. The prefix is fixed, so two different ids never
/// give one element id, and no tool's id equals a built-in entry's.
pub fn tool_button_id(id: &str) -> ElementId {
    ElementId::Name(format!("rail-tool-{id}").into())
}

/// `text` as the app shows what a plugin says: each control character, line
/// or paragraph separator and bidirectional mark, override or isolate a
/// space, the spaces of each run made one, trimmed, and cut to `max`
/// characters, the last of them an ellipsis when cut.
pub(crate) fn shown_text(text: &str, max: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if hides_or_reorders(c) { ' ' } else { c })
        .collect();
    let line = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    let mut cut: String = line.chars().take(max.saturating_sub(1)).collect();
    cut.truncate(cut.trim_end().len());
    cut.push(ELLIPSIS);
    cut
}

/// A control character (tabs and line breaks among them), U+2028 and
/// U+2029, and the bidirectional formatting characters: the marks U+061C,
/// U+200E and U+200F, the embeddings and overrides U+202A to U+202E and the
/// isolates U+2066 to U+2069. The record's detail cleans its texts by the
/// same rule ([`crate::detail_vm`]).
pub(crate) fn hides_or_reorders(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
        )
}
