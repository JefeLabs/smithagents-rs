//! The color of each part of the window a person can name: the title bar,
//! the side panes, the tool rail, the frame, the chat, the accent and their
//! own messages. Each part defaults to a token of the theme, so a built-in
//! theme looks the same until a part is changed.

use std::collections::BTreeMap;

use crate::color::{contrast_ratio, Srgb};
use crate::state::SidePaneText;
use crate::tokens::Appearance;

/// A part of the window with a color of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    TitleBarBackground,
    TitleBarText,
    SidebarBackground,
    SidebarText,
    SidebarMutedText,
    /// The selected row of a side pane's list (the token `accent`).
    SidebarSelectedRow,
    RailBackground,
    RailIcon,
    /// The tile behind the rail's shown entry.
    RailSelectedTile,
    FrameBackground,
    FrameText,
    FrameMutedText,
    FrameBorder,
    ChatBackground,
    ChatText,
    /// What paints with the token `primary`: primary buttons, chosen items,
    /// links (not the token named `accent`).
    Accent,
    AccentText,
    /// The person's own message bubbles.
    MessageBackground,
    MessageText,
}

impl Part {
    /// Every part, in the order the theme editor shows them.
    pub const ALL: [Part; 19] = [
        Part::TitleBarBackground,
        Part::TitleBarText,
        Part::SidebarBackground,
        Part::SidebarText,
        Part::SidebarMutedText,
        Part::SidebarSelectedRow,
        Part::RailBackground,
        Part::RailIcon,
        Part::RailSelectedTile,
        Part::FrameBackground,
        Part::FrameText,
        Part::FrameMutedText,
        Part::FrameBorder,
        Part::ChatBackground,
        Part::ChatText,
        Part::Accent,
        Part::AccentText,
        Part::MessageBackground,
        Part::MessageText,
    ];

    /// The part's name in a theme file. Fixed: a saved theme names its
    /// colors with these.
    pub fn key(self) -> &'static str {
        match self {
            Part::TitleBarBackground => "title-bar.background",
            Part::TitleBarText => "title-bar.text",
            Part::SidebarBackground => "sidebar.background",
            Part::SidebarText => "sidebar.text",
            Part::SidebarMutedText => "sidebar.muted-text",
            Part::SidebarSelectedRow => "sidebar.selected-row",
            Part::RailBackground => "rail.background",
            Part::RailIcon => "rail.icon",
            Part::RailSelectedTile => "rail.selected-tile",
            Part::FrameBackground => "frame.background",
            Part::FrameText => "frame.text",
            Part::FrameMutedText => "frame.muted-text",
            Part::FrameBorder => "frame.border",
            Part::ChatBackground => "chat.background",
            Part::ChatText => "chat.text",
            Part::Accent => "accent.color",
            Part::AccentText => "accent.text",
            Part::MessageBackground => "your-messages.background",
            Part::MessageText => "your-messages.text",
        }
    }

    /// The token the part starts as. `None` only for
    /// [`Part::RailSelectedTile`], which starts as `secondary` darkened (see
    /// [`RAIL_TILE_DARKEN`]).
    pub fn default_token(self) -> Option<&'static str> {
        Some(match self {
            Part::TitleBarBackground | Part::RailBackground | Part::FrameBackground => "card-2",
            Part::TitleBarText | Part::RailIcon | Part::FrameText => "card-2-foreground",
            Part::SidebarBackground => "card",
            Part::SidebarText => "card-foreground",
            Part::SidebarMutedText | Part::FrameMutedText => "muted-foreground",
            Part::SidebarSelectedRow => "accent",
            Part::RailSelectedTile => return None,
            Part::FrameBorder => "border",
            Part::ChatBackground => "center-pane",
            Part::ChatText => "center-pane-foreground",
            Part::Accent => "primary",
            Part::AccentText => "primary-foreground",
            Part::MessageBackground => "muted",
            Part::MessageText => "foreground",
        })
    }
}

/// How much the toolkit darkens `secondary` for its selected ghost button
/// (HSL lightness × (1 − amount)): (dark, light).
pub const RAIL_TILE_DARKEN: (f64, f64) = (0.2, 0.1);

/// A color for each part of the window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegionColors(BTreeMap<Part, Srgb>);

impl RegionColors {
    /// Each part from its default token; the tile from `secondary`, darkened
    /// as the toolkit darkens its selected ghost button for `appearance`. A
    /// part whose token is missing is left out.
    pub fn from_tokens(colors: &BTreeMap<String, Srgb>, appearance: Appearance) -> RegionColors {
        let mut regions = RegionColors::default();
        for part in Part::ALL {
            let color = match part.default_token() {
                Some(token) => colors.get(token).copied(),
                None => colors
                    .get("secondary")
                    .map(|secondary| secondary.darken_hsl(rail_tile_darken(appearance))),
            };
            if let Some(color) = color {
                regions.set(part, color);
            }
        }
        regions
    }

    /// The part's color, or `None` if its token was missing.
    pub fn get(&self, part: Part) -> Option<Srgb> {
        self.0.get(&part).copied()
    }

    /// Changes the part's color.
    pub fn set(&mut self, part: Part, color: Srgb) {
        self.0.insert(part, color);
    }

    /// These colors with the side panes' text quieted to `level`: Text
    /// softened toward the pane down to the level's target on it, and Muted
    /// text down to its own target, never under its floor on the Selected
    /// row. Nothing else changes, and Same as main changes nothing.
    pub fn with_side_pane_text(&self, level: SidePaneText) -> RegionColors {
        let mut colors = self.clone();
        let (Some(targets), Some(pane)) =
            (side_pane_targets(level), self.get(Part::SidebarBackground))
        else {
            return colors;
        };
        if let Some(text) = self.get(Part::SidebarText) {
            colors.set(
                Part::SidebarText,
                soften(text, pane, &[(pane, targets.text)]),
            );
        }
        if let Some(muted) = self.get(Part::SidebarMutedText) {
            let mut floors = vec![(pane, targets.muted)];
            if let Some(row) = self.get(Part::SidebarSelectedRow) {
                floors.push((row, targets.selected_row));
            }
            colors.set(Part::SidebarMutedText, soften(muted, pane, &floors));
        }
        colors
    }
}

/// The contrast targets of a side pane text level: Text and Muted text on
/// the pane, and Muted text's floor on the Selected row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidePaneTargets {
    pub text: f64,
    pub muted: f64,
    pub selected_row: f64,
}

/// The targets of `level`; none for Same as main, which changes nothing.
pub fn side_pane_targets(level: SidePaneText) -> Option<SidePaneTargets> {
    let (text, muted, selected_row) = match level {
        SidePaneText::SameAsMain => return None,
        SidePaneText::Soft => (10.0, 6.0, 4.5),
        SidePaneText::Muted => (7.0, 4.5, 4.5),
        SidePaneText::Faint => (4.5, 3.0, 3.0),
    };
    Some(SidePaneTargets {
        text,
        muted,
        selected_row,
    })
}

/// `text` mixed toward `toward` in steps of 0.01, stopping before the first
/// step at which its contrast on any `(surface, ratio)` floor falls under
/// that ratio; `text` itself when a floor fails at the start, so it is
/// never strengthened, and when there is no floor, so it is never mixed all
/// the way into `toward`.
pub fn soften(text: Srgb, toward: Srgb, floors: &[(Srgb, f64)]) -> Srgb {
    let holds = |color: Srgb| {
        floors
            .iter()
            .all(|&(surface, ratio)| contrast_ratio(color, surface) >= ratio)
    };
    if floors.is_empty() || !holds(text) {
        return text;
    }
    let mut softened = text;
    for step in 1..=100_u8 {
        let next = text.mix(toward, f64::from(step) / 100.0);
        if !holds(next) {
            break;
        }
        softened = next;
    }
    softened
}

fn rail_tile_darken(appearance: Appearance) -> f64 {
    match appearance {
        Appearance::Dark => RAIL_TILE_DARKEN.0,
        Appearance::Light => RAIL_TILE_DARKEN.1,
    }
}
