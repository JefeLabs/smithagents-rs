use smithagents_theme::color::{Oklch, Srgb};
use smithagents_theme::tokens::{Appearance, ThemeSet, COLOR_TOKENS};

#[test]
fn shipped_themes_have_every_token() {
    let set = ThemeSet::embedded();
    for id in ["smith-light", "smith-dark"] {
        let n = set.native(id).unwrap().expect(id);
        for t in COLOR_TOKENS {
            assert!(n.colors.contains_key(*t), "{id} missing {t}");
        }
    }
}

#[test]
fn backgrounds_have_expected_luminance() {
    let set = ThemeSet::embedded();
    let light = set.native("smith-light").unwrap().unwrap();
    let dark = set.native("smith-dark").unwrap().unwrap();
    assert!(light.colors["background"].relative_luminance() > 0.9);
    assert!(dark.colors["background"].relative_luminance() < 0.05);
}

#[test]
fn agent_color_uses_theme_lightness_and_chroma() {
    let n = ThemeSet::embedded().native("smith-light").unwrap().unwrap();
    let expected = Oklch {
        l: 0.62,
        c: 0.10,
        h: 190.0,
    }
    .to_srgb()
    .unwrap();
    assert_eq!(n.agent_color(190.0), expected);
}

#[test]
fn unknown_id_is_none() {
    assert_eq!(ThemeSet::embedded().native("nope").unwrap(), None);
}

#[test]
fn out_of_gamut_token_returns_error() {
    let mut set = ThemeSet::embedded().clone();
    let dark = set
        .themes
        .iter_mut()
        .find(|t| t.appearance == Appearance::Dark)
        .unwrap();
    dark.colors.insert(
        "background".into(),
        Oklch {
            l: 0.7,
            c: 0.4,
            h: 150.0,
        },
    );
    let dark_id = dark.id.clone();
    let err = set.native(&dark_id).unwrap_err();
    assert!(err.to_string().contains("outside the sRGB gamut"));
}

#[test]
fn agent_color_clamps_out_of_gamut_gracefully() {
    let mut n = ThemeSet::embedded().native("smith-dark").unwrap().unwrap();
    n.agent_c = 0.5; // way outside sRGB gamut
    n.agent_l = 1.5; // outside [0, 1]
    assert_eq!(
        n.agent_color(150.0),
        Srgb {
            r: 255,
            g: 255,
            b: 255
        }
    );
    n.agent_l = f64::NAN;
    let fallback = n.agent_color(150.0);
    assert_eq!(fallback.r, fallback.g);
    assert_eq!(fallback.g, fallback.b);
}
