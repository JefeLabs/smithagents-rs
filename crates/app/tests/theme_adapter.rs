use std::path::Path;

use gpui_kit::component::theme::{ThemeMode, ThemeSet as GpuiThemeSet};
use gpui_kit::WindowAppearance;
use serde_json::Value;
use smithagents_app::theme_adapter::{
    agent_accent, appearance_from_window, initial_text_color, more_readable, region_colors,
    region_parts, srgb_to_hsla, theme_set_json, token_color, ColorSource, Region, COLOR_KEY_MAP,
};
use smithagents_core::palette::palette;
use smithagents_theme::color::{contrast_ratio, Oklch, Srgb};
use smithagents_theme::regions::Part;
use smithagents_theme::tokens::{Appearance, ThemeSet};

fn parse(set: &ThemeSet) -> Value {
    serde_json::from_str(&theme_set_json(set).unwrap()).expect("valid json")
}

fn config<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .unwrap_or_else(|| panic!("no theme {name}"))
}

#[test]
fn one_config_per_theme_with_mode() {
    let set = ThemeSet::embedded();
    let v = parse(set);
    assert_eq!(v["themes"].as_array().unwrap().len(), 2);
    assert_eq!(config(&v, "smith-dark")["mode"], "dark");
    assert_eq!(config(&v, "smith-light")["mode"], "light");
}

#[test]
fn every_toolkit_key_keeps_todays_colour() {
    let set = ThemeSet::embedded();
    let v = parse(set);
    for theme in &set.themes {
        let native = set.native(&theme.id).unwrap().unwrap();
        let colors = &config(&v, &theme.id)["colors"];
        for (key, token) in TODAY_KEYS {
            let want = native.colors[*token].hex();
            assert_eq!(colors[*key], want.as_str(), "{} {key}", theme.id);
        }
    }
}

#[test]
fn output_is_deterministic() {
    let set = ThemeSet::embedded();
    assert_eq!(theme_set_json(set).unwrap(), theme_set_json(set).unwrap());
}

#[test]
fn parses_with_gpui_components_own_deserializer() {
    let set = ThemeSet::embedded();
    let parsed: GpuiThemeSet = serde_json::from_str(&theme_set_json(set).unwrap()).unwrap();
    assert_eq!(parsed.themes.len(), 2);
    let dark = parsed
        .themes
        .iter()
        .find(|t| t.name == "smith-dark")
        .unwrap();
    assert_eq!(dark.mode, ThemeMode::Dark);
    let native = set.native("smith-dark").unwrap().unwrap();
    assert_eq!(
        dark.colors.background.as_ref().map(|s| s.to_string()),
        Some(native.colors["background"].hex())
    );
}

fn repo_tokens() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../design/tokens")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

#[test]
fn a_third_theme_file_appears_without_code_changes() {
    let dir = tempfile::tempdir().unwrap();
    let tokens = dir.path().join("tokens");
    copy_dir(&repo_tokens(), &tokens);
    let mut third: Value = serde_json::from_str(
        &std::fs::read_to_string(tokens.join("themes/smith-light.json")).unwrap(),
    )
    .unwrap();
    third["id"] = "smith-third".into();
    third["name"] = "Smith Third".into();
    std::fs::write(
        tokens.join("themes/smith-third.json"),
        serde_json::to_string(&third).unwrap(),
    )
    .unwrap();
    let set = ThemeSet::load_dir(&tokens).unwrap();
    let v = parse(&set);
    assert_eq!(v["themes"].as_array().unwrap().len(), 3);
    assert_eq!(config(&v, "smith-third")["mode"], "light");
}

#[test]
fn agent_accent_for_light_theme_matches_the_plan_value() {
    let set = ThemeSet::embedded();
    let native = set.native("smith-light").unwrap().unwrap();
    let want = Oklch {
        l: 0.62,
        c: 0.10,
        h: 190.0,
    }
    .to_srgb()
    .unwrap();
    assert_eq!(agent_accent(&native, 190.0), want);
}

#[test]
fn window_appearance_maps_to_appearance() {
    assert_eq!(
        appearance_from_window(WindowAppearance::Dark),
        Appearance::Dark
    );
    assert_eq!(
        appearance_from_window(WindowAppearance::VibrantDark),
        Appearance::Dark
    );
    assert_eq!(
        appearance_from_window(WindowAppearance::Light),
        Appearance::Light
    );
    assert_eq!(
        appearance_from_window(WindowAppearance::VibrantLight),
        Appearance::Light
    );
}

/// Each toolkit key and the token whose color it took before the parts of
/// the window had colors of their own, pinned literally so a wrong pairing
/// fails.
const TODAY_KEYS: &[(&str, &str)] = &[
    ("background", "background"),
    ("foreground", "foreground"),
    ("border", "border"),
    ("input.border", "input"),
    ("ring", "ring"),
    ("selection.background", "selection"),
    ("accent.background", "accent"),
    ("accent.foreground", "accent-foreground"),
    ("primary.background", "primary"),
    ("primary.foreground", "primary-foreground"),
    ("secondary.background", "secondary"),
    ("secondary.foreground", "secondary-foreground"),
    ("muted.background", "muted"),
    ("muted.foreground", "muted-foreground"),
    ("popover.background", "popover"),
    ("popover.foreground", "popover-foreground"),
    ("list.background", "card"),
    ("list.hover.background", "muted"),
    ("list.active.background", "selection"),
    ("list.active.border", "ring"),
    ("list.highlight.foreground", "ring"),
    ("tab_bar.background", "card-2"),
    ("tab.foreground", "muted-foreground"),
    ("tab.active.background", "center-pane"),
    ("tab.active.foreground", "center-pane-foreground"),
    ("sidebar.background", "card"),
    ("sidebar.foreground", "card-foreground"),
    ("title_bar.background", "card-2"),
    ("title_bar.border", "card-2"),
    ("status_bar.background", "card-2"),
    ("status_bar.border", "card-2"),
    ("base.red", "status-error"),
    ("base.green", "status-ok"),
    ("base.yellow", "status-warn"),
    ("base.blue", "status-info"),
    ("danger.background", "status-error"),
    ("success.background", "status-ok"),
    ("warning.background", "status-warn"),
    ("info.background", "status-info"),
];

/// Where each toolkit key takes its color: the part it paints, or a token.
const PINNED: &[(&str, ColorSource)] = &[
    ("background", ColorSource::Token("background")),
    ("foreground", ColorSource::Token("foreground")),
    ("border", ColorSource::Part(Part::FrameBorder)),
    ("input.border", ColorSource::Token("input")),
    ("ring", ColorSource::Token("ring")),
    ("selection.background", ColorSource::Token("selection")),
    ("accent.background", ColorSource::Token("accent")),
    ("accent.foreground", ColorSource::Token("accent-foreground")),
    ("primary.background", ColorSource::Part(Part::Accent)),
    ("primary.foreground", ColorSource::Part(Part::AccentText)),
    ("secondary.background", ColorSource::Token("secondary")),
    (
        "secondary.foreground",
        ColorSource::Token("secondary-foreground"),
    ),
    ("muted.background", ColorSource::Token("muted")),
    ("muted.foreground", ColorSource::Token("muted-foreground")),
    ("popover.background", ColorSource::Token("popover")),
    (
        "popover.foreground",
        ColorSource::Token("popover-foreground"),
    ),
    (
        "list.background",
        ColorSource::Part(Part::SidebarBackground),
    ),
    ("list.hover.background", ColorSource::Token("muted")),
    ("list.active.background", ColorSource::Token("selection")),
    ("list.active.border", ColorSource::Token("ring")),
    ("list.highlight.foreground", ColorSource::Token("ring")),
    (
        "tab_bar.background",
        ColorSource::Part(Part::FrameBackground),
    ),
    ("tab.foreground", ColorSource::Part(Part::FrameMutedText)),
    (
        "tab.active.background",
        ColorSource::Part(Part::ChatBackground),
    ),
    ("tab.active.foreground", ColorSource::Part(Part::ChatText)),
    (
        "sidebar.background",
        ColorSource::Part(Part::SidebarBackground),
    ),
    ("sidebar.foreground", ColorSource::Part(Part::SidebarText)),
    (
        "title_bar.background",
        ColorSource::Part(Part::TitleBarBackground),
    ),
    (
        "title_bar.border",
        ColorSource::Part(Part::TitleBarBackground),
    ),
    (
        "status_bar.background",
        ColorSource::Part(Part::TitleBarBackground),
    ),
    (
        "status_bar.border",
        ColorSource::Part(Part::TitleBarBackground),
    ),
    ("base.red", ColorSource::Token("status-error")),
    ("base.green", ColorSource::Token("status-ok")),
    ("base.yellow", ColorSource::Token("status-warn")),
    ("base.blue", ColorSource::Token("status-info")),
    ("danger.background", ColorSource::Token("status-error")),
    ("success.background", ColorSource::Token("status-ok")),
    ("warning.background", ColorSource::Token("status-warn")),
    ("info.background", ColorSource::Token("status-info")),
];

#[test]
fn mapping_table_is_the_pinned_list() {
    let mut got: Vec<_> = COLOR_KEY_MAP.to_vec();
    let mut want: Vec<_> = PINNED.to_vec();
    got.sort();
    want.sort();
    assert_eq!(got, want);
    // A key that paints a part starts as the token it read before.
    for (key, source) in PINNED {
        let today = TODAY_KEYS.iter().find(|(k, _)| k == key).map(|(_, t)| *t);
        let starts_as = match source {
            ColorSource::Token(token) => Some(*token),
            ColorSource::Part(part) => part.default_token(),
        };
        assert_eq!(starts_as, today, "{key}");
    }
}

#[test]
fn every_mapped_key_is_a_real_gpui_component_key() {
    let set = ThemeSet::embedded();
    let parsed: GpuiThemeSet = serde_json::from_str(&theme_set_json(set).unwrap()).unwrap();
    for theme in &parsed.themes {
        let colors = serde_json::to_value(&theme.colors).unwrap();
        for (key, _) in COLOR_KEY_MAP {
            assert!(
                colors[*key].is_string(),
                "{}: key {key} is not a gpui-component color key",
                theme.name
            );
        }
    }
}

#[test]
fn each_config_carries_a_highlight_theme_for_its_mode() {
    let set = ThemeSet::embedded();
    let parsed: GpuiThemeSet = serde_json::from_str(&theme_set_json(set).unwrap()).unwrap();
    for theme in &parsed.themes {
        let h = theme.highlight.as_ref().expect("highlight block");
        let native = set.native(&theme.name).unwrap().unwrap();
        let bg = gpui_kit::component::theme::try_parse_color(&native.colors["background"].hex())
            .unwrap();
        assert_eq!(h.editor_background, Some(bg), "{}", theme.name);
    }
}

#[test]
fn srgb_to_hsla_keeps_the_color() {
    let red = srgb_to_hsla(Srgb { r: 255, g: 0, b: 0 });
    assert!(red.h.abs() < 1e-6 && (red.s - 1.0).abs() < 1e-6 && (red.l - 0.5).abs() < 1e-6);
    assert_eq!(red.a, 1.0);

    // Every theme's accent for a few hues survives the trip back to 8-bit RGB.
    let set = ThemeSet::embedded();
    for theme in &set.themes {
        let native = set.native(&theme.id).unwrap().unwrap();
        for hue in [0.0, 95.0, 210.0, 300.0] {
            let srgb = agent_accent(&native, hue);
            let back = srgb_to_hsla(srgb).to_rgb();
            let byte = |v: f32| (v * 255.0).round() as u8;
            assert_eq!(
                (byte(back.r), byte(back.g), byte(back.b)),
                (srgb.r, srgb.g, srgb.b),
                "{} hue {hue}",
                theme.id
            );
        }
    }
}

#[test]
fn region_mapping_is_pinned() {
    let want = [
        (Region::Center, Some((Part::ChatBackground, Part::ChatText))),
        (
            Region::LeftPane,
            Some((Part::SidebarBackground, Part::SidebarText)),
        ),
        (
            Region::RightPane,
            Some((Part::SidebarBackground, Part::SidebarText)),
        ),
        (Region::Settings, None),
        (
            Region::TitleBar,
            Some((Part::TitleBarBackground, Part::TitleBarText)),
        ),
        (Region::Rail, Some((Part::RailBackground, Part::RailIcon))),
        (
            Region::TabStrip,
            Some((Part::FrameBackground, Part::FrameText)),
        ),
        (
            Region::BottomBar,
            Some((Part::TitleBarBackground, Part::TitleBarText)),
        ),
    ];
    for (region, parts) in want {
        assert_eq!(region_parts(region), parts, "{region:?}");
    }
}

#[test]
fn region_colors_follow_the_parts() {
    let set = ThemeSet::embedded();
    let (surface, icon) = (Srgb { r: 1, g: 2, b: 3 }, Srgb { r: 4, g: 5, b: 6 });
    for theme in &set.themes {
        let mut native = set.native(&theme.id).unwrap().unwrap();
        native.regions.set(Part::RailBackground, surface);
        native.regions.set(Part::RailIcon, icon);
        assert_eq!(
            region_colors(&native, Region::Rail),
            Some((srgb_to_hsla(surface), srgb_to_hsla(icon))),
            "{}",
            theme.id
        );
    }
}

#[test]
fn gpui_rows_agree_with_the_region_mapping() {
    let get = |key: &str| {
        COLOR_KEY_MAP
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, source)| *source)
    };
    let surface = |region| region_parts(region).map(|(surface, _)| ColorSource::Part(surface));
    let text = |region| region_parts(region).map(|(_, text)| ColorSource::Part(text));
    assert_eq!(get("title_bar.background"), surface(Region::TitleBar));
    assert_eq!(get("status_bar.background"), surface(Region::TitleBar));
    assert_eq!(get("tab_bar.background"), surface(Region::TabStrip));
    assert_eq!(get("sidebar.background"), surface(Region::LeftPane));
    assert_eq!(get("tab.active.background"), surface(Region::Center));
    assert_eq!(get("tab.active.foreground"), text(Region::Center));
}

const WHITE: Srgb = Srgb {
    r: 255,
    g: 255,
    b: 255,
};
const BLACK: Srgb = Srgb { r: 0, g: 0, b: 0 };

#[test]
fn the_more_readable_candidate_wins() {
    let light = Srgb {
        r: 240,
        g: 240,
        b: 245,
    };
    let dark = Srgb {
        r: 20,
        g: 22,
        b: 30,
    };
    assert_eq!(more_readable(WHITE, light, dark), dark);
    assert_eq!(more_readable(BLACK, light, dark), light);
    assert_eq!(
        more_readable(WHITE, dark, light),
        dark,
        "order does not matter"
    );
    // A tie keeps the first.
    assert_eq!(more_readable(dark, light, light), light);
}

#[test]
fn an_initial_is_readable_on_every_agent_color_in_both_themes() {
    let set = ThemeSet::embedded();
    for theme in &set.themes {
        let native = set.native(&theme.id).unwrap().unwrap();
        let (fg, bg) = (
            native.colors["center-pane-foreground"],
            native.colors["background"],
        );
        for color in palette() {
            let accent = agent_accent(&native, color.h);
            let chosen = initial_text_color(&native, accent).expect("both tokens exist");
            assert!(chosen == fg || chosen == bg, "{} hue {}", theme.id, color.h);
            let other = if chosen == fg { bg } else { fg };
            assert!(
                contrast_ratio(chosen, accent) >= contrast_ratio(other, accent),
                "{} hue {}",
                theme.id,
                color.h
            );
            assert!(
                contrast_ratio(chosen, accent) >= 4.5,
                "{} hue {}: {:.2}",
                theme.id,
                color.h,
                contrast_ratio(chosen, accent)
            );
        }
    }
}

#[test]
fn token_color_reads_the_native_theme() {
    let set = ThemeSet::embedded();
    let native = set.native("smith-dark").unwrap().unwrap();
    for token in [
        "status-info",
        "status-ok",
        "status-error",
        "muted-foreground",
        "ring",
    ] {
        assert_eq!(
            token_color(&native, token),
            Some(srgb_to_hsla(native.colors[token])),
            "{token}"
        );
    }
    assert_eq!(token_color(&native, "no-such-token"), None);
}
