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

/// The files under `src` drawn in no region, each with its reason: they may
/// read the toolkit's colors and the tokens directly. Every other file under
/// `src/views`, and `shell.rs`, reads its colors through its region's
/// mapping.
const OUTSIDE_REGIONS: &[(&str, &str)] = &[
    (
        "views/action_start.rs",
        "the action form, a dialog, and a start's notices",
    ),
    ("views/question.rs", "a question before an action, a dialog"),
    ("views/run_sheet.rs", "the approval sheet"),
    ("views/monitor_sheet.rs", "the monitor's sheet"),
    ("views/fields_sheet.rs", "the fields sheet"),
    (
        "views/input_form.rs",
        "the typed inputs, drawn inside the action form, the sheets and the pull request's form",
    ),
    (
        "views/pull_request_form.rs",
        "the pull request's form, a dialog",
    ),
    ("views/action_runs_watch.rs", "the runs' notices"),
    ("views/agents/close.rs", "Close agent's questions, dialogs"),
    ("views/workspaces/remove.rs", "Remove…'s question, a dialog"),
    (
        "views/workspaces/sign_ins_popover.rs",
        "the Workspace card's sign-ins, a popover",
    ),
    (
        "views/workspaces/mod.rs",
        "the start page, drawn over the shell, in no region",
    ),
    ("views/workspaces/form.rs", "the start page's forms"),
    (
        "views/workspaces/check.rs",
        "a machine's check, on the start page",
    ),
    (
        "views/workspaces/steps.rs",
        "a daemon's steps, on the start page",
    ),
    (
        "views/workspaces/daemon_log.rs",
        "a daemon's log, on the start page",
    ),
];

/// Reads past the mapping in a file that also paints a region: the file, the
/// read, how many times the file holds it, and why it is no region's color.
const READS_OUTSIDE_REGIONS: &[(&str, &str, usize, &str)] = &[
    (
        "views/agents/mod.rs",
        "cx.theme().popover_foreground",
        2,
        "the agent's hover card and the pane's notices, popovers",
    ),
    (
        "views/agents/mod.rs",
        "cx.theme().muted_foreground",
        1,
        "the agent's hover card, a popover",
    ),
    (
        "views/agents/mod.rs",
        "cx.theme().border",
        1,
        "the hover card's divider, a popover",
    ),
    (
        "views/agents/new_agent.rs",
        "cx.theme().muted_foreground",
        1,
        "the New agent picker, a menu",
    ),
    (
        "views/feedback/mod.rs",
        "cx.theme().popover_foreground",
        1,
        "the pane's question, a dialog",
    ),
    (
        "views/feedback/mod.rs",
        "cx.theme().muted_foreground",
        1,
        "the pane's question, a dialog",
    ),
    (
        "views/feedback/submit.rs",
        "cx.theme().muted_foreground",
        1,
        "the repository menu",
    ),
    (
        "views/intents/create.rs",
        "cx.theme().muted_foreground",
        1,
        "the repository menu",
    ),
    (
        "views/intents/actions.rs",
        "cx.theme().link",
        1,
        "the pull request's link, in the toolkit's link color, which follows the Accent",
    ),
    (
        "views/record_pane/actions.rs",
        "cx.theme().popover_foreground",
        1,
        "the pane's notices",
    ),
    (
        "views/record_pane/clone.rs",
        "cx.theme().popover_foreground",
        1,
        "the clone's dialog",
    ),
    (
        "views/record_pane/clone.rs",
        "cx.theme().muted_foreground",
        1,
        "the clone's dialog",
    ),
    (
        "views/record_pane/clone.rs",
        "token_paint(",
        1,
        "the clone's dialog",
    ),
    (
        "views/settings/isolation.rs",
        "cx.theme().popover_foreground",
        1,
        "Build image's question, a dialog",
    ),
    (
        "views/settings/isolation.rs",
        "cx.theme().muted_foreground",
        1,
        "Build image's question, a dialog",
    ),
    (
        "views/settings/repositories.rs",
        "cx.theme().popover_foreground",
        1,
        "Turn off's question, a dialog",
    ),
    (
        "views/settings/repositories.rs",
        "cx.theme().muted_foreground",
        1,
        "Turn off's question, a dialog",
    ),
    (
        "views/settings/repositories.rs",
        "cx.theme().secondary_foreground",
        1,
        "the meta repository's tag, the toolkit's secondary tag, which draws its own fill",
    ),
    (
        "views/sign_ins.rs",
        "token_paint(",
        1,
        "the sign-ins' rows, drawn in Settings and in the card's popover alike, \
         read tokens that have no part in either",
    ),
    (
        "views/center.rs",
        "cx.theme().popover_foreground",
        1,
        "the chat's notices",
    ),
    (
        "views/rail.rs",
        "cx.theme()",
        1,
        "the divider above the tools is the toolkit's border, which reads Frame border",
    ),
    (
        "views/agent_bar.rs",
        "cx.theme().border",
        2,
        "the bar above the chat draws its lines and muted text in the toolkit's own colors",
    ),
    (
        "views/agent_bar.rs",
        "cx.theme().muted_foreground",
        2,
        "the bar above the chat draws its lines and muted text in the toolkit's own colors",
    ),
    (
        "views/banner.rs",
        "cx.theme()",
        1,
        "the connection banner above the chat draws in the toolkit's own colors",
    ),
];

/// The toolkit theme's fields that are no color.
const NOT_COLORS: [&str; 6] = [
    "radius",
    "radius_lg",
    "font_family",
    "font_size",
    "mono_font_family",
    "mono_font_size",
];

/// A source file's text before its unit tests, which paint nothing.
fn product_code(text: &str) -> &str {
    text.split("#[cfg(test)]\nmod tests").next().unwrap_or(text)
}

/// Each read of a color past the regions' mapping in `text`, with how many
/// times it appears: a bare `token_paint(`, `token_color(`, `part_color(`, a
/// color field of the toolkit's theme (`cx.theme().border`), and the theme
/// bound whole (`cx.theme()`), whose fields are then read by name. Comment
/// lines are no reads.
fn reads_past_the_mapping(text: &str) -> BTreeMap<String, usize> {
    let code: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();
    let text = code.join("\n");
    let mut reads = BTreeMap::new();
    let bare_token_paint =
        text.matches("token_paint(").count() - text.matches("region_token_paint(").count();
    for (read, count) in [
        ("token_paint(", bare_token_paint),
        ("token_color(", text.matches("token_color(").count()),
        ("part_color(", text.matches("part_color(").count()),
    ] {
        if count > 0 {
            reads.insert(read.to_owned(), count);
        }
    }
    for (at, _) in text.match_indices("cx.theme()") {
        let rest = text[at + "cx.theme()".len()..].trim_start();
        let field: String = rest
            .strip_prefix('.')
            .unwrap_or_default()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if NOT_COLORS.contains(&field.as_str()) {
            continue;
        }
        let read = if field.is_empty() {
            "cx.theme()".to_owned()
        } else {
            format!("cx.theme().{field}")
        };
        *reads.entry(read).or_default() += 1;
    }
    reads
}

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
    let mut files = rust_files(&src.join("views"));
    files.push(src.join("shell.rs"));
    assert!(files.len() > 50, "the views are found: {}", files.len());
    let mut found = Vec::new();
    let mut outside = Vec::new();
    for path in &files {
        let text = std::fs::read_to_string(path).unwrap();
        let text = product_code(&text);
        let file = path.strip_prefix(&src).unwrap().to_string_lossy();
        for token in REGION_TOKENS {
            assert!(!text.contains(token), "{file} names {token}");
        }
        if OUTSIDE_REGIONS.iter().any(|(name, _)| *name == file) {
            outside.push(file.into_owned());
            continue;
        }
        for (read, count) in reads_past_the_mapping(text) {
            let allowed = READS_OUTSIDE_REGIONS
                .iter()
                .find(|(name, allowed, _, _)| *name == file && *allowed == read)
                .map_or(0, |(_, _, times, _)| *times);
            if count != allowed {
                found.push(format!("{file}: {read} {count} times, {allowed} allowed"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "reads past the regions' mapping:\n{}",
        found.join("\n")
    );
    let named: Vec<&str> = OUTSIDE_REGIONS.iter().map(|(name, _)| *name).collect();
    assert_eq!(outside.len(), named.len(), "every file named is found");
    for (file, read, times, _) in READS_OUTSIDE_REGIONS {
        let text = std::fs::read_to_string(src.join(file)).unwrap();
        let count = reads_past_the_mapping(product_code(&text))
            .get(*read)
            .copied();
        assert_eq!(count, Some(*times), "{file}: {read}");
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
