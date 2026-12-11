//! Headless checks of the color of each part of the window
//! (`smithagents_theme::regions`): each part defaults to a token of the
//! theme, so a built-in theme looks the same until a part is changed; each
//! region and each token with a part reads its part; and the views that
//! paint a region read their colors through it.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::ui::{open_shell_options, FakeAppearance};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{Entity, TestAppContext};
use smithagents_app::model::ShellModel;
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_app::theme_adapter::{
    part_paint, region_colors, region_token_paint, region_token_part, srgb_to_hsla, Region,
};
use smithagents_theme::color::Srgb;
use smithagents_theme::native::NativeTheme;
use smithagents_theme::regions::Part;
use smithagents_theme::tokens::{Appearance, ThemeSet};

/// Each region's surface and text tokens before the parts of the window had
/// colors of their own, named literally.
const TODAY: [(Region, &str, &str); 8] = [
    (Region::Center, "center-pane", "center-pane-foreground"),
    (Region::LeftPane, "card", "card-foreground"),
    (Region::RightPane, "card", "card-foreground"),
    (Region::Settings, "card", "card-foreground"),
    (Region::TitleBar, "card-2", "card-2-foreground"),
    (Region::Rail, "card-2", "card-2-foreground"),
    (Region::TabStrip, "card-2", "card-2-foreground"),
    (Region::BottomBar, "card-2", "card-2-foreground"),
];

/// The surface and text part of each region that has parts (all but
/// Settings).
const REGION_PARTS: [(Region, Part, Part); 7] = [
    (Region::Center, Part::ChatBackground, Part::ChatText),
    (Region::LeftPane, Part::SidebarBackground, Part::SidebarText),
    (
        Region::RightPane,
        Part::SidebarBackground,
        Part::SidebarText,
    ),
    (
        Region::TitleBar,
        Part::TitleBarBackground,
        Part::TitleBarText,
    ),
    (Region::Rail, Part::RailBackground, Part::RailIcon),
    (Region::TabStrip, Part::FrameBackground, Part::FrameText),
    (
        Region::BottomBar,
        Part::TitleBarBackground,
        Part::TitleBarText,
    ),
];

/// The tokens a region may read through a part, and one that never does.
const TOKENS: [&str; 6] = [
    "muted-foreground",
    "border",
    "primary",
    "primary-foreground",
    "accent",
    "ring",
];

/// The part each of [`TOKENS`] reads in each region; `None` reads the token.
const TOKEN_PARTS: [(Region, [Option<Part>; 6]); 8] = [
    (Region::Center, OTHER_REGION),
    (Region::LeftPane, SIDE_PANE),
    (Region::RightPane, SIDE_PANE),
    (Region::Settings, OTHER_REGION),
    (Region::TitleBar, OTHER_REGION),
    (Region::Rail, OTHER_REGION),
    (
        Region::TabStrip,
        [
            Some(Part::FrameMutedText),
            Some(Part::FrameBorder),
            Some(Part::Accent),
            Some(Part::AccentText),
            None,
            None,
        ],
    ),
    (Region::BottomBar, OTHER_REGION),
];

/// A side pane's row of [`TOKEN_PARTS`].
const SIDE_PANE: [Option<Part>; 6] = [
    Some(Part::SidebarMutedText),
    Some(Part::FrameBorder),
    Some(Part::Accent),
    Some(Part::AccentText),
    Some(Part::SidebarSelectedRow),
    None,
];

/// The row of [`TOKEN_PARTS`] for every region but the side panes and the
/// tab strip: no part of its own for `muted-foreground` or `accent`.
const OTHER_REGION: [Option<Part>; 6] = [
    None,
    Some(Part::FrameBorder),
    Some(Part::Accent),
    Some(Part::AccentText),
    None,
    None,
];

#[test]
fn every_region_paints_todays_colours_in_both_themes() {
    let set = ThemeSet::embedded();
    for id in ["smith-dark", "smith-light"] {
        let native = set.native(id).unwrap().unwrap();
        for (region, surface, text) in TODAY {
            assert_eq!(
                region_colors(&native, region),
                Some((
                    srgb_to_hsla(native.colors[surface]),
                    srgb_to_hsla(native.colors[text])
                )),
                "{id} {region:?}"
            );
        }
    }
}

/// Gives each part of `native` a color of its own, none of them a token's,
/// and returns them.
fn distinct_parts(native: &mut NativeTheme) -> BTreeMap<Part, Srgb> {
    let given: BTreeMap<Part, Srgb> = Part::ALL
        .into_iter()
        .zip(1u8..)
        .map(|(part, n)| (part, Srgb { r: n, g: 1, b: 2 }))
        .collect();
    for (part, color) in &given {
        assert!(
            !native.colors.values().any(|token| token == color),
            "{}: {part:?}'s new color is a token's",
            native.id
        );
        native.regions.set(*part, *color);
    }
    given
}

#[test]
fn region_colors_follow_the_parts() {
    let set = ThemeSet::embedded();
    for id in ["smith-dark", "smith-light"] {
        let mut native = set.native(id).unwrap().unwrap();
        let given = distinct_parts(&mut native);
        for (region, surface, text) in REGION_PARTS {
            assert_eq!(
                region_colors(&native, region),
                Some((srgb_to_hsla(given[&surface]), srgb_to_hsla(given[&text]))),
                "{id} {region:?}"
            );
        }
        assert_eq!(
            region_colors(&native, Region::Settings),
            Some((
                srgb_to_hsla(native.colors["card"]),
                srgb_to_hsla(native.colors["card-foreground"])
            )),
            "{id}: Settings keeps the base's tokens"
        );
    }
}

#[test]
fn a_token_with_a_part_reads_the_part_in_its_region() {
    for (region, parts) in TOKEN_PARTS {
        for (token, part) in TOKENS.into_iter().zip(parts) {
            assert_eq!(region_token_part(region, token), part, "{region:?} {token}");
        }
    }
}

#[gpui_kit::test]
fn a_token_read_in_a_region_paints_its_part_or_else_the_token(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut native = ThemeSet::embedded().native("smith-dark").unwrap().unwrap();
    let given = distinct_parts(&mut native);
    cx.update(|cx| {
        for (region, parts) in TOKEN_PARTS {
            for (token, part) in TOKENS.into_iter().zip(parts) {
                let expected = match part {
                    Some(part) => srgb_to_hsla(given[&part]),
                    None => srgb_to_hsla(native.colors[token]),
                };
                assert_eq!(
                    region_token_paint(Some(&native), region, token, cx),
                    expected,
                    "{region:?} {token}"
                );
            }
        }
        for part in Part::ALL {
            assert_eq!(
                part_paint(Some(&native), part, cx),
                srgb_to_hsla(given[&part]),
                "{part:?}"
            );
        }
        // Without a native theme (never in the app): the toolkit's
        // foreground, for a token with a part and one without.
        let foreground = cx.theme().foreground;
        assert_eq!(
            region_token_paint(None, Region::LeftPane, "muted-foreground", cx),
            foreground
        );
        assert_eq!(
            region_token_paint(None, Region::Center, "ring", cx),
            foreground
        );
        assert_eq!(part_paint(None, Part::Accent, cx), foreground);
    });
}

/// The files under `src` that paint a side pane, a bar, the rail, the chat
/// or the Settings pane: every token they read goes through the region's
/// mapping.
const REGION_FILES: &[&str] = &[
    "views/agents/mod.rs",
    "views/workspaces/card.rs",
    "views/feedback/mod.rs",
    "views/feedback/annotator.rs",
    "views/intents/mod.rs",
    "views/record_pane.rs",
    "views/tool_view.rs",
    "views/tool_table.rs",
    "views/filter_bar.rs",
    "views/changes.rs",
    "views/alerts.rs",
    "views/title_bar.rs",
    "views/rail.rs",
    "views/status_bar.rs",
    "views/chat/mod.rs",
    "views/settings/radio_group.rs",
    "views/feedback/hold.rs",
    "views/settings/secrets.rs",
    "views/settings/isolation.rs",
    "views/center.rs",
    "shell.rs",
];

/// The tokens a region's surface and text were before the parts of the
/// window: no view names them.
const REGION_TOKENS: [&str; 6] = [
    "\"card\"",
    "\"card-foreground\"",
    "\"card-2\"",
    "\"card-2-foreground\"",
    "\"center-pane\"",
    "\"center-pane-foreground\"",
];

/// Every `.rs` file under `dir`, at any depth.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
    let mut files = Vec::new();
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("an entry of {}: {e}", dir.display()))
            .path();
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
    files
}

#[test]
fn views_read_colours_through_their_region() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in REGION_FILES {
        let text = std::fs::read_to_string(src.join(file)).unwrap();
        assert_eq!(
            text.matches("token_paint(").count(),
            text.matches("region_token_paint(").count(),
            "{file} reads a token with token_paint"
        );
        for direct in ["token_color(", "part_color("] {
            assert!(
                !text.contains(direct),
                "{file} reads a color past its region with {direct}"
            );
        }
    }
    let views = rust_files(&src.join("views"));
    assert!(views.len() > REGION_FILES.len(), "the views are found");
    for file in views {
        let text = std::fs::read_to_string(&file).unwrap();
        for token in REGION_TOKENS {
            assert!(!text.contains(token), "{} names {token}", file.display());
        }
    }
}

/// The toolkit's selected ghost button (`secondary_active`), as 8-bit sRGB.
fn toolkit_tile(cx: &mut TestAppContext) -> (bool, Srgb) {
    cx.update(|cx| {
        let theme = cx.theme();
        let rgb = theme.secondary_active.to_rgb();
        let channel = |v: f32| (v * 255.0).round() as u8;
        (
            theme.mode.is_dark(),
            Srgb {
                r: channel(rgb.r),
                g: channel(rgb.g),
                b: channel(rgb.b),
            },
        )
    })
}

/// The applied native theme's appearance and its rail tile part.
fn applied_tile(cx: &mut TestAppContext, shell: &Entity<Shell>) -> (Appearance, Option<Srgb>) {
    shell.read_with(cx, |shell, cx| {
        let Some(native) = shell.state().read(cx).native_theme() else {
            panic!("the shell has a native theme");
        };
        (
            native.appearance,
            native.regions.get(Part::RailSelectedTile),
        )
    })
}

#[gpui_kit::test]
fn the_rail_tile_part_is_the_toolkits_selected_tile(cx: &mut TestAppContext) {
    let os = FakeAppearance::new(Appearance::Dark);
    let (_window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: ShellModel::new(),
            system_appearance: Some(os.clone()),
            ..Default::default()
        },
        (1200., 800.),
    );
    cx.run_until_parked();
    let (dark_mode, dark_tile) = toolkit_tile(cx);
    assert_eq!(
        applied_tile(cx, &shell),
        (Appearance::Dark, Some(dark_tile))
    );
    assert!(dark_mode, "System starts from the dark OS");

    cx.update(|cx| os.set(Appearance::Light, cx));
    cx.run_until_parked();
    let (light_mode, light_tile) = toolkit_tile(cx);
    assert_eq!(
        applied_tile(cx, &shell),
        (Appearance::Light, Some(light_tile))
    );
    assert!(!light_mode, "System follows the OS to light");
    assert_ne!(dark_tile, light_tile);
}
