//! The icon each tool shows: a name from the app's catalog
//! ([`catalog_icon_path`]), drawn by the app's own asset source, or the
//! generic one ([`GENERIC_TOOL_ICON`]).
//!
//! An icon FILE a plugin ships is not drawn, for now, and the app never asks
//! the daemon for its bytes: a tool whose icon is a file shows the generic
//! icon. The daemon checks a file before it serves one (plain shapes, small
//! numbers, no references), but an SVG parser follows multipliers that no
//! check of the file can bound: an arc's radius, units, the `viewBox`'s
//! scale, composed transforms, nested viewports and the stroker's tolerance.
//! A third party's SVG is therefore never handed to GPUI's parser as it was
//! written (the plan's decision 14). Drawing file icons safely, from a form
//! the daemon writes out itself, is a later part of the roadmap.

use gpui_kit::component::Icon;
use gpui_kit::{Hsla, SharedString, Styled as _};
use smithagents_core::plugin::{IconRef, ToolInfo};

use crate::assets::{catalog_icon_path, GENERIC_TOOL_ICON};

/// What a tool's button draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolIcon {
    /// A catalog icon's path, `icons/<name>.svg`.
    Catalog(SharedString),
    /// [`GENERIC_TOOL_ICON`].
    Generic,
}

/// Decides what a tool's icon is. It holds nothing today: a catalog name
/// needs nothing fetched, and a file is not drawn. It stays the one place
/// that decides, in the shell's state (`ShellState::tool_icons`), so that
/// the day file icons are drawn safely, what they need (fetched forms by
/// tool and version, one Workspace's apart from another's) comes back
/// here and the views that ask it do not change. It is made with
/// `IconCache::default()` only, so that what it gains then changes none of
/// its callers.
#[derive(Debug, Default)]
pub struct IconCache {
    _held: (),
}

impl IconCache {
    /// What `tool` draws: its catalog icon when it names one the catalog
    /// has, else the generic icon (no icon, a name the catalog does not
    /// have, an icon file).
    pub fn icon(&self, tool: &ToolInfo) -> ToolIcon {
        match &tool.icon {
            Some(IconRef::Name { name }) => {
                catalog_icon_path(name).map_or(ToolIcon::Generic, ToolIcon::Catalog)
            }
            Some(IconRef::File { .. }) | None => ToolIcon::Generic,
        }
    }
}

/// `icon` as an element in `color`: `Icon::empty().path(..)` for a catalog
/// icon, `Icon::new(GENERIC_TOOL_ICON)` for the generic one. Both are the
/// app's own icons, served by its asset source.
pub fn icon_element(icon: &ToolIcon, color: Hsla) -> Icon {
    match icon {
        ToolIcon::Catalog(path) => Icon::empty().path(path.clone()),
        ToolIcon::Generic => Icon::new(GENERIC_TOOL_ICON),
    }
    .text_color(color)
}
