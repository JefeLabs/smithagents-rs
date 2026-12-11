use std::collections::BTreeSet;

use smithagents_theme::regions::{Part, RegionColors, RAIL_TILE_DARKEN};
use smithagents_theme::tokens::{Appearance, ThemeSet};

/// Each part but the rail's tile and the token it paints with today, named
/// literally so the test never reads the mapping it checks.
const TODAY: [(Part, &str); 18] = [
    (Part::TitleBarBackground, "card-2"),
    (Part::TitleBarText, "card-2-foreground"),
    (Part::SidebarBackground, "card"),
    (Part::SidebarText, "card-foreground"),
    (Part::SidebarMutedText, "muted-foreground"),
    (Part::SidebarSelectedRow, "accent"),
    (Part::RailBackground, "card-2"),
    (Part::RailIcon, "card-2-foreground"),
    (Part::FrameBackground, "card-2"),
    (Part::FrameText, "card-2-foreground"),
    (Part::FrameMutedText, "muted-foreground"),
    (Part::FrameBorder, "border"),
    (Part::ChatBackground, "center-pane"),
    (Part::ChatText, "center-pane-foreground"),
    (Part::Accent, "primary"),
    (Part::AccentText, "primary-foreground"),
    (Part::MessageBackground, "muted"),
    (Part::MessageText, "foreground"),
];

#[test]
fn every_part_starts_as_todays_token_in_both_themes() {
    let set = ThemeSet::embedded();
    for id in ["smith-dark", "smith-light"] {
        let native = set.native(id).unwrap().unwrap();
        for (part, token) in TODAY {
            assert_eq!(
                native.regions.get(part),
                Some(native.colors[token]),
                "{id}: {part:?} paints with {token}"
            );
            assert_eq!(part.default_token(), Some(token), "{part:?}");
        }
    }
    assert_eq!(Part::ALL.len(), 19);
    for part in Part::ALL {
        let in_today = TODAY.iter().any(|(today, _)| *today == part);
        assert_eq!(in_today, part != Part::RailSelectedTile, "{part:?}");
    }
    assert_eq!(Part::RailSelectedTile.default_token(), None);
}

#[test]
fn the_rail_tile_is_secondary_darkened_as_the_toolkit_does() {
    let set = ThemeSet::embedded();
    let dark = set.native("smith-dark").unwrap().unwrap();
    let light = set.native("smith-light").unwrap().unwrap();
    assert_eq!(
        dark.regions.get(Part::RailSelectedTile),
        Some(dark.colors["secondary"].darken_hsl(0.2))
    );
    assert_eq!(
        light.regions.get(Part::RailSelectedTile),
        Some(light.colors["secondary"].darken_hsl(0.1))
    );
    assert_eq!(RAIL_TILE_DARKEN, (0.2, 0.1));
}

#[test]
fn the_keys_are_the_editor_s_and_distinct() {
    assert_eq!(
        Part::ALL.map(Part::key),
        [
            "title-bar.background",
            "title-bar.text",
            "sidebar.background",
            "sidebar.text",
            "sidebar.muted-text",
            "sidebar.selected-row",
            "rail.background",
            "rail.icon",
            "rail.selected-tile",
            "frame.background",
            "frame.text",
            "frame.muted-text",
            "frame.border",
            "chat.background",
            "chat.text",
            "accent.background",
            "accent.text",
            "your-messages.background",
            "your-messages.text",
        ]
    );
    let distinct: BTreeSet<&str> = Part::ALL.iter().map(|part| part.key()).collect();
    assert_eq!(distinct.len(), Part::ALL.len());
}

#[test]
fn a_missing_token_leaves_its_part_out() {
    let mut colors = ThemeSet::embedded()
        .native("smith-dark")
        .unwrap()
        .unwrap()
        .colors;
    colors.remove("card");
    let regions = RegionColors::from_tokens(&colors, Appearance::Dark);
    assert_eq!(regions.get(Part::SidebarBackground), None);
    assert_eq!(
        regions.get(Part::ChatBackground),
        Some(colors["center-pane"])
    );
}
