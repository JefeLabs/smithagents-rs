use std::collections::BTreeSet;

use smithagents_theme::color::{contrast_ratio, Srgb};
use smithagents_theme::regions::{side_pane_targets, soften, Part, RegionColors, RAIL_TILE_DARKEN};
use smithagents_theme::state::SidePaneText;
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
            "accent.color",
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
    colors.remove("secondary");
    let regions = RegionColors::from_tokens(&colors, Appearance::Dark);
    assert_eq!(regions.get(Part::SidebarBackground), None);
    assert_eq!(regions.get(Part::RailSelectedTile), None, "no secondary");
    assert_eq!(
        regions.get(Part::ChatBackground),
        Some(colors["center-pane"])
    );
}

/// The parts named, as an array, after a match with no wildcard: a part
/// added to the enum does not build here until it is named, and then it is
/// counted.
macro_rules! every_part {
    ($($part:ident),* $(,)?) => {{
        fn named(part: Part) {
            match part {
                $(Part::$part => {})*
            }
        }
        let _ = named;
        [$(Part::$part),*]
    }};
}

#[test]
fn all_holds_every_part_once() {
    let every = every_part![
        TitleBarBackground,
        TitleBarText,
        SidebarBackground,
        SidebarText,
        SidebarMutedText,
        SidebarSelectedRow,
        RailBackground,
        RailIcon,
        RailSelectedTile,
        FrameBackground,
        FrameText,
        FrameMutedText,
        FrameBorder,
        ChatBackground,
        ChatText,
        Accent,
        AccentText,
        MessageBackground,
        MessageText,
    ];
    assert_eq!(Part::ALL.len(), every.len());
    for part in every {
        let times = Part::ALL.iter().filter(|all| **all == part).count();
        assert_eq!(times, 1, "{part:?} is in ALL {times} times");
    }
}

const WHITE: Srgb = Srgb {
    r: 255,
    g: 255,
    b: 255,
};
const BLACK: Srgb = Srgb { r: 0, g: 0, b: 0 };
const GREY: Srgb = Srgb {
    r: 100,
    g: 100,
    b: 100,
};

/// The side pane text levels past Same as main, each with its contrast
/// floors named literally: Text and Muted text on the pane, and Muted text
/// on the Selected row.
const LEVELS: [(SidePaneText, f64, f64, f64); 3] = [
    (SidePaneText::Soft, 10.0, 6.0, 4.5),
    (SidePaneText::Muted, 7.0, 4.5, 4.5),
    (SidePaneText::Faint, 4.5, 3.0, 3.0),
];

/// `part` of `regions`, which every built-in theme has.
fn part_of(regions: &RegionColors, part: Part) -> Srgb {
    regions
        .get(part)
        .unwrap_or_else(|| panic!("the theme has {part:?}"))
}

#[test]
fn same_as_main_changes_nothing() {
    let set = ThemeSet::embedded();
    for id in ["smith-dark", "smith-light"] {
        let native = set.native(id).unwrap().unwrap();
        assert_eq!(
            native.regions.with_side_pane_text(SidePaneText::SameAsMain),
            native.regions,
            "{id}"
        );
        assert_eq!(
            native.clone().with_side_pane_text(SidePaneText::SameAsMain),
            native,
            "{id}"
        );
    }
    assert!(side_pane_targets(SidePaneText::SameAsMain).is_none());
}

#[test]
fn each_level_is_weaker_and_stays_readable_in_both_themes() {
    let set = ThemeSet::embedded();
    for id in ["smith-dark", "smith-light"] {
        let base = set.native(id).unwrap().unwrap().regions;
        let pane = part_of(&base, Part::SidebarBackground);
        let row = part_of(&base, Part::SidebarSelectedRow);
        let start_muted = contrast_ratio(part_of(&base, Part::SidebarMutedText), pane);
        let start_on_row = contrast_ratio(part_of(&base, Part::SidebarMutedText), row);
        let mut text_before = contrast_ratio(part_of(&base, Part::SidebarText), pane);
        let mut muted_before = start_muted;
        for (level, text_floor, muted_floor, row_floor) in LEVELS {
            let quiet = base.with_side_pane_text(level);
            let text = contrast_ratio(part_of(&quiet, Part::SidebarText), pane);
            let muted = contrast_ratio(part_of(&quiet, Part::SidebarMutedText), pane);
            let on_row = contrast_ratio(part_of(&quiet, Part::SidebarMutedText), row);
            assert!(
                text < text_before,
                "{id} {level:?}: Text falls, {text} after {text_before}"
            );
            assert!(text >= text_floor, "{id} {level:?}: Text at {text}");
            assert!(
                muted <= muted_before,
                "{id} {level:?}: Muted text never rises, {muted} after {muted_before}"
            );
            assert!(
                muted >= muted_floor.min(start_muted),
                "{id} {level:?}: Muted text at {muted}"
            );
            assert!(
                on_row >= row_floor.min(start_on_row),
                "{id} {level:?}: Muted text on the Selected row at {on_row}"
            );
            assert!(
                text >= muted,
                "{id} {level:?}: Text {text} under Muted text {muted}"
            );
            for part in Part::ALL {
                if !matches!(part, Part::SidebarText | Part::SidebarMutedText) {
                    assert_eq!(quiet.get(part), base.get(part), "{id} {level:?}: {part:?}");
                }
            }
            (text_before, muted_before) = (text, muted);
        }
    }
}

#[test]
fn soften_stops_at_its_floors_and_never_strengthens() {
    // White toward black, floored at 7:1 on black: it stops within a step
    // of the floor.
    let soft = soften(WHITE, BLACK, &[(BLACK, 7.0)]);
    let ratio = contrast_ratio(soft, BLACK);
    assert!((7.0..7.3).contains(&ratio), "{soft:?} at {ratio}");
    // A floor already failed at the start: the text is kept as it is.
    assert_eq!(soften(GREY, BLACK, &[(BLACK, 21.0)]), GREY);
    // The second floor is reached first and stops it there.
    let two = soften(WHITE, BLACK, &[(BLACK, 3.0), (GREY, 4.5)]);
    let on_grey = contrast_ratio(two, GREY);
    assert!(
        (4.5..4.75).contains(&on_grey),
        "{two:?} at {on_grey} on grey"
    );
    // No floor gives it nothing to stop at: the text is kept as it is.
    assert_eq!(soften(WHITE, BLACK, &[]), WHITE, "no floor");
}
