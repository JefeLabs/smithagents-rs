//! The icon each tool shows: a name from the app's catalog
//! ([`catalog_icon_path`]), a file its plugin ships, which the daemon serves
//! and the shell asks for once per tool and version ([`IconCache`]), or the
//! generic one ([`GENERIC_TOOL_ICON`]).
//!
//! An icon file is data from outside. The daemon checked it (an SVG of a few
//! elements, at most 32 KiB), and the app checks it again: it holds at most
//! [`MAX_ICON_BYTES`] of one, never writes it anywhere and never logs it (the
//! `Debug` output here gives its length only), and draws it only as an
//! image, a mask in one colour from GPUI's SVG renderer ([`icon_element`]).
//! It is never parsed into the app's own elements. A file that renderer
//! cannot read, an empty one or one over the limit draws the generic icon,
//! and is not asked for again until the next `PluginsLoaded`
//! ([`IconCache::forget_failures`]).
//!
//! The cache lives in the shell's state, so it belongs to one Workspace and
//! goes with its shell: two Workspaces may run the same plugin at different
//! versions.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use gpui_kit::component::Icon;
use gpui_kit::{Hsla, SharedString, Styled as _, SvgRenderer};
use smithagents_core::plugin::{IconRef, ToolInfo};

use crate::assets::{catalog_icon_path, GENERIC_TOOL_ICON};
use crate::link::LinkError;

/// The largest icon file the app holds: the daemon's own limit.
pub const MAX_ICON_BYTES: usize = 32 * 1024;

/// What a tool's button draws.
#[derive(Clone, PartialEq)]
pub enum ToolIcon {
    /// A catalog icon's path, `icons/<name>.svg`.
    Catalog(SharedString),
    /// The bytes of the tool's icon file, at the version the tool names.
    File(Arc<[u8]>),
    /// [`GENERIC_TOOL_ICON`].
    Generic,
}

/// Says how long a file is, never what it holds.
impl fmt::Debug for ToolIcon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToolIcon::Catalog(path) => f.debug_tuple("Catalog").field(path).finish(),
            ToolIcon::File(bytes) => write!(f, "File({} bytes)", bytes.len()),
            ToolIcon::Generic => f.write_str("Generic"),
        }
    }
}

/// An icon file to ask the daemon for: the tool's, at the version it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconWant {
    /// `<plugin>:<tool>`.
    pub tool_id: String,
    pub plugin_id: String,
    /// The tool's id within its plugin.
    pub tool: String,
    pub version: String,
}

/// The icon files of one shell's tools, by tool id: the version being asked
/// for, and the last answer, at the version it was asked for (its bytes, or
/// a failure). One fetch per tool is in flight at a time, so the number at
/// once is at most the number of tools.
#[derive(Default)]
pub struct IconCache {
    entries: HashMap<String, Entry>,
}

#[derive(Default)]
struct Entry {
    /// The version being fetched.
    asking: Option<String>,
    /// The version last answered, and its bytes or `None` for a failure.
    answer: Option<(String, Option<Arc<[u8]>>)>,
}

/// Says how long each file is, never what it holds.
impl fmt::Debug for IconCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut map = f.debug_map();
        for (tool, entry) in &self.entries {
            let answer = entry.answer.as_ref().map(|(version, bytes)| {
                let held = match bytes {
                    Some(bytes) => format!("{} bytes", bytes.len()),
                    None => "failed".to_owned(),
                };
                format!("{version}: {held}")
            });
            map.entry(tool, &(entry.asking.as_deref(), answer));
        }
        map.finish()
    }
}

impl IconCache {
    /// What `tool` draws: its catalog icon, the bytes of its file at the
    /// version it names, or the generic icon (no icon, a name the catalog
    /// does not have, a file not held at that version).
    pub fn icon(&self, tool: &ToolInfo) -> ToolIcon {
        match &tool.icon {
            Some(IconRef::Name { name }) => {
                catalog_icon_path(name).map_or(ToolIcon::Generic, ToolIcon::Catalog)
            }
            Some(IconRef::File { version }) => match self.answer(&tool.id) {
                Some((held, Some(bytes))) if held == version => ToolIcon::File(bytes.clone()),
                _ => ToolIcon::Generic,
            },
            None => ToolIcon::Generic,
        }
    }

    /// File icons neither held at their version, in flight, nor failed at
    /// it; each tool once.
    pub fn wanted(&self, tools: &[ToolInfo]) -> Vec<IconWant> {
        let mut seen = HashSet::new();
        tools
            .iter()
            .filter_map(|tool| {
                let Some(IconRef::File { version }) = &tool.icon else {
                    return None;
                };
                if !seen.insert(tool.id.as_str()) {
                    return None;
                }
                let settled = self.entries.get(&tool.id).is_some_and(|entry| {
                    entry.asking.is_some()
                        || entry
                            .answer
                            .as_ref()
                            .is_some_and(|(held, _)| held == version)
                });
                (!settled).then(|| IconWant {
                    tool_id: tool.id.clone(),
                    plugin_id: tool.plugin_id.clone(),
                    tool: tool.tool_id.clone(),
                    version: version.clone(),
                })
            })
            .collect()
    }

    /// `want` is being asked for.
    pub fn started(&mut self, want: &IconWant) {
        self.entries.entry(want.tool_id.clone()).or_default().asking = Some(want.version.clone());
    }

    /// Takes in the answer to `want`, under its version, in place of what
    /// the tool held. Empty bytes and bytes over [`MAX_ICON_BYTES`] count as
    /// a failure. An answer to anything but the fetch in flight for the tool
    /// is dropped.
    pub fn answered(&mut self, want: &IconWant, bytes: Result<Vec<u8>, ()>) {
        let Some(entry) = self.entries.get_mut(&want.tool_id) else {
            return;
        };
        if entry.asking.as_ref() != Some(&want.version) {
            return;
        }
        entry.asking = None;
        let bytes = bytes
            .ok()
            .filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_ICON_BYTES)
            .map(Arc::from);
        entry.answer = Some((want.version.clone(), bytes));
    }

    /// At each `PluginsLoaded`: failed icons are asked for again.
    pub fn forget_failures(&mut self) {
        for entry in self.entries.values_mut() {
            if matches!(entry.answer, Some((_, None))) {
                entry.answer = None;
            }
        }
        self.entries
            .retain(|_, entry| entry.asking.is_some() || entry.answer.is_some());
    }

    /// Keeps only what `tools` still name: an answer at a version its tool
    /// no longer names, or of a tool no longer listed, is dropped. A fetch
    /// in flight is kept, so that it stays the only one for its tool.
    pub(crate) fn retain_named(&mut self, tools: &[ToolInfo]) {
        let named: HashMap<&str, &str> = tools
            .iter()
            .filter_map(|tool| match &tool.icon {
                Some(IconRef::File { version }) => Some((tool.id.as_str(), version.as_str())),
                _ => None,
            })
            .collect();
        for (tool, entry) in &mut self.entries {
            let still_named = entry
                .answer
                .as_ref()
                .is_some_and(|(held, _)| named.get(tool.as_str()) == Some(&held.as_str()));
            if !still_named {
                entry.answer = None;
            }
        }
        self.entries
            .retain(|_, entry| entry.asking.is_some() || entry.answer.is_some());
    }

    fn answer(&self, tool: &str) -> Option<&(String, Option<Arc<[u8]>>)> {
        self.entries.get(tool)?.answer.as_ref()
    }
}

/// The bytes of the daemon's `answer` to `want` when `renderer`, the one
/// that draws them, can read them as an SVG: text of at most
/// [`MAX_ICON_BYTES`], parsed and dropped. Anything else is `Err(())`,
/// logged with the tool and why, never with the bytes. The version the
/// daemon tags the bytes with is not compared: they are held under the
/// version the tool named when asked.
pub(crate) fn drawable(
    want: &IconWant,
    answer: Result<(Vec<u8>, String), LinkError>,
    renderer: &SvgRenderer,
) -> Result<Vec<u8>, ()> {
    let why = match answer {
        Err(e) => format!("it could not be read ({e})"),
        Ok((bytes, _)) if bytes.is_empty() => "it is empty".to_owned(),
        Ok((bytes, _)) if bytes.len() > MAX_ICON_BYTES => {
            format!(
                "it is {} bytes, over the limit of {MAX_ICON_BYTES}",
                bytes.len()
            )
        }
        Ok((bytes, _))
            if std::str::from_utf8(&bytes).is_err() || renderer.parse_svg(&bytes).is_err() =>
        {
            "it is not an SVG the app can draw".to_owned()
        }
        Ok((bytes, _)) => return Ok(bytes),
    };
    tracing::debug!(
        tool = %want.tool_id,
        version = %want.version,
        "a tool's icon file is not drawn, {why}: it shows the generic icon"
    );
    Err(())
}

/// `icon` as an element in `color`: `Icon::empty().path(..)`,
/// `Icon::default().data(..)` (GPUI draws the bytes as a mask, in `color`)
/// or `Icon::new(GENERIC_TOOL_ICON)`.
pub fn icon_element(icon: &ToolIcon, color: Hsla) -> Icon {
    match icon {
        ToolIcon::Catalog(path) => Icon::empty().path(path.clone()),
        ToolIcon::File(bytes) => Icon::default().data(bytes),
        ToolIcon::Generic => Icon::new(GENERIC_TOOL_ICON),
    }
    .text_color(color)
}
