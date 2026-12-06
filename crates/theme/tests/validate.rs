use smithagents_theme::color::Oklch;
use smithagents_theme::tokens::{Appearance, ThemeSet};
use smithagents_theme::validate::{validate, ValidationError as E};

fn set() -> ThemeSet {
    ThemeSet::embedded().clone()
}

fn errors(set: &ThemeSet) -> Vec<E> {
    validate(set).expect_err("expected validation errors")
}

fn of(set: &mut ThemeSet, a: Appearance) -> &mut smithagents_theme::tokens::ThemeFile {
    set.themes.iter_mut().find(|t| t.appearance == a).unwrap()
}

#[test]
fn shipped_set_is_valid() {
    assert_eq!(validate(ThemeSet::embedded()), Ok(()));
}

#[test]
fn missing_token() {
    let mut s = set();
    of(&mut s, Appearance::Dark).colors.remove("border");
    let e = errors(&s);
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(matches!(&e[0], E::MissingToken { token, .. } if token == "border"));
}

#[test]
fn unknown_token() {
    let mut s = set();
    let o = Oklch {
        l: 0.5,
        c: 0.0,
        h: 0.0,
    };
    of(&mut s, Appearance::Dark)
        .colors
        .insert("bogus".into(), o);
    let e = errors(&s);
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(matches!(&e[0], E::UnknownToken { token, .. } if token == "bogus"));
}

#[test]
fn out_of_gamut() {
    let mut s = set();
    of(&mut s, Appearance::Dark).colors.insert(
        "background".into(),
        Oklch {
            l: 0.7,
            c: 0.4,
            h: 150.0,
        },
    );
    let e = errors(&s);
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(matches!(&e[0], E::OutOfGamut { token, .. } if token == "background"));
}

#[test]
fn low_contrast() {
    let mut s = set();
    let t = of(&mut s, Appearance::Dark);
    let mut fg = t.colors["foreground"];
    fg.l = 0.5;
    t.colors.insert("foreground".into(), fg);
    let e = errors(&s);
    assert!(
        e.iter().any(|e| matches!(e,
            E::LowContrast { foreground, background, .. }
            if foreground == "foreground" && background == "background")),
        "{e:?}"
    );
}

#[test]
fn status_error_hue() {
    let mut s = set();
    let t = of(&mut s, Appearance::Dark);
    let mut c = t.colors["status-error"];
    c.h = 250.0;
    t.colors.insert("status-error".into(), c);
    let e = errors(&s);
    assert!(
        e.iter().any(|e| matches!(e,
            E::StatusHueOutsideReservedRange { token, .. } if token == "status-error")),
        "{e:?}"
    );
}

#[test]
fn info_too_saturated() {
    let mut s = set();
    let t = of(&mut s, Appearance::Dark);
    let mut c = t.colors["status-info"];
    c.c = 0.2;
    t.colors.insert("status-info".into(), c);
    let e = errors(&s);
    assert!(
        e.iter().any(|e| matches!(e, E::InfoTooSaturated { .. })),
        "{e:?}"
    );
}

#[test]
fn agent_low_contrast() {
    let mut s = set();
    let t = of(&mut s, Appearance::Light);
    t.agent.l = 0.72;
    t.agent.c = 0.12;
    let e = errors(&s);
    assert!(!e.is_empty());
    assert!(
        e.iter().all(|e| matches!(e, E::AgentLowContrast { .. })),
        "{e:?}"
    );
    for h in &s.agent_hues {
        assert!(
            e.iter()
                .any(|e| matches!(e, E::AgentLowContrast { hue, .. } if hue == h)),
            "no error for hue {h}: {e:?}"
        );
    }
}

#[test]
fn bad_theme_ids() {
    for id in ["Smith Dark", "system"] {
        let mut s = set();
        of(&mut s, Appearance::Dark).id = id.into();
        let e = errors(&s);
        assert!(
            e.iter()
                .any(|e| matches!(e, E::BadThemeId { id: i } if i == id)),
            "{e:?}"
        );
    }
}

#[test]
fn duplicate_ids() {
    let mut s = set();
    let t = of(&mut s, Appearance::Dark).clone();
    s.themes.push(t);
    let e = errors(&s);
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(matches!(&e[0], E::DuplicateThemeId { .. }));
}

#[test]
fn missing_light_theme() {
    let mut s = set();
    s.themes.retain(|t| t.appearance != Appearance::Light);
    let e = errors(&s);
    assert!(
        e.iter().any(|e| matches!(
            e,
            E::MissingAppearance {
                appearance: Appearance::Light
            }
        )),
        "{e:?}"
    );
}

#[test]
fn bad_system_pair() {
    let mut s = set();
    s.base.system_pair.light = s.base.system_pair.dark.clone();
    let e = errors(&s);
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(matches!(
        &e[0],
        E::BadSystemPair {
            which: Appearance::Light,
            ..
        }
    ));
}

#[test]
fn fonts_and_text_scale() {
    let mut s = set();
    s.base.fonts.clear();
    assert!(errors(&s).iter().any(|e| matches!(e, E::NoFonts)));
    let mut s = set();
    s.base.text_scale.default = s.base.text_scale.max + 1.0;
    assert!(errors(&s).iter().any(|e| matches!(e, E::BadTextScale)));
    let mut s = set();
    s.base.text_scale.min = f64::NAN;
    assert!(errors(&s).iter().any(|e| matches!(e, E::BadTextScale)));
}

#[test]
fn two_mutations_report_both() {
    let mut s = set();
    of(&mut s, Appearance::Dark).colors.remove("border");
    s.base.fonts.clear();
    let e = errors(&s);
    assert!(e.iter().any(|e| matches!(e, E::MissingToken { .. })));
    assert!(e.iter().any(|e| matches!(e, E::NoFonts)));
}

#[test]
fn missing_reserved_hue_range_is_reported_and_other_rules_still_run() {
    let mut s = set();
    s.reserved_hue_ranges.remove("yellow");
    // Break an unrelated rule to prove validation continues.
    of(&mut s, Appearance::Dark).colors.remove("border");
    let e = errors(&s);
    assert_eq!(
        e.iter()
            .filter(|x| matches!(x, E::MissingReservedHueRange { name } if name == "yellow"))
            .count(),
        1,
        "{e:?}"
    );
    assert!(e
        .iter()
        .any(|x| matches!(x, E::MissingToken { token, .. } if token == "border")));
}

#[test]
fn bad_font_id() {
    let mut s = set();
    s.base.fonts[0].id = "a\"b".into();
    let e = errors(&s);
    assert!(
        e.iter()
            .any(|x| matches!(x, E::BadFontId { id } if id == "a\"b")),
        "{e:?}"
    );
}

#[test]
fn duplicate_font_id() {
    let mut s = set();
    let dup = s.base.fonts[0].clone();
    s.base.fonts.push(dup.clone());
    let e = errors(&s);
    assert!(
        e.iter()
            .any(|x| matches!(x, E::DuplicateFontId { id } if *id == dup.id)),
        "{e:?}"
    );
}

#[test]
fn missing_card_2() {
    let mut s = set();
    of(&mut s, Appearance::Light).colors.remove("card-2");
    let e = errors(&s);
    assert!(
        e.iter()
            .any(|e| matches!(e, E::MissingToken { token, .. } if token == "card-2")),
        "{e:?}"
    );
}

#[test]
fn low_contrast_card_2_foreground() {
    let mut s = set();
    let t = of(&mut s, Appearance::Dark);
    let mut fg = t.colors["card-2-foreground"];
    fg.l = 0.4;
    t.colors.insert("card-2-foreground".into(), fg);
    let e = errors(&s);
    assert!(
        e.iter().any(|e| matches!(e,
            E::LowContrast { foreground, background, .. }
            if foreground == "card-2-foreground" && background == "card-2")),
        "{e:?}"
    );
}

#[test]
fn agent_low_contrast_against_card_2() {
    // Make card-2 the only surface an agent color fails against.
    let mut s = set();
    let t = of(&mut s, Appearance::Dark);
    t.colors.insert(
        "card-2".into(),
        Oklch {
            l: 0.72,
            c: 0.0,
            h: 0.0,
        },
    );
    let e = errors(&s);
    assert!(
        e.iter().any(|e| matches!(e,
            E::AgentLowContrast { against, .. } if against == "card-2")),
        "{e:?}"
    );
}

#[test]
fn indistinct_card_surfaces() {
    let mut s = set();
    let t = of(&mut s, Appearance::Dark);
    let card = t.colors["card"];
    t.colors.insert("card-2".into(), card);
    let e = errors(&s);
    assert!(
        e.iter().any(|e| matches!(e,
            E::IndistinctSurfaces { a, b, .. } if a == "card" && b == "card-2")),
        "{e:?}"
    );
}

#[test]
fn missing_center() {
    let mut s = set();
    of(&mut s, Appearance::Dark).colors.remove("center-pane");
    let e = errors(&s);
    assert!(
        e.iter()
            .any(|e| matches!(e, E::MissingToken { token, .. } if token == "center-pane")),
        "{e:?}"
    );
}

#[test]
fn low_contrast_center_foreground() {
    let mut s = set();
    let t = of(&mut s, Appearance::Light);
    let mut fg = t.colors["center-pane-foreground"];
    fg.l = 0.8;
    t.colors.insert("center-pane-foreground".into(), fg);
    let e = errors(&s);
    assert!(
        e.iter().any(|e| matches!(e,
            E::LowContrast { foreground, background, .. }
            if foreground == "center-pane-foreground" && background == "center-pane")),
        "{e:?}"
    );
}

#[test]
fn agent_low_contrast_against_center() {
    let mut s = set();
    let t = of(&mut s, Appearance::Dark);
    t.colors.insert(
        "center-pane".into(),
        Oklch {
            l: 0.72,
            c: 0.0,
            h: 0.0,
        },
    );
    let e = errors(&s);
    assert!(
        e.iter().any(|e| matches!(e,
            E::AgentLowContrast { against, .. } if against == "center-pane")),
        "{e:?}"
    );
}

#[test]
fn primary_must_stand_out_from_card_2() {
    // The update chip is a `primary` pill on the `card-2` title bar: a
    // control surface needs 3:1 against what it sits on.
    let mut s = set();
    let t = of(&mut s, Appearance::Light);
    let card_2 = t.colors["card-2"];
    t.colors.insert("primary".into(), card_2);
    let e = errors(&s);
    assert!(
        e.iter().any(|e| matches!(e,
            E::LowContrast { foreground, background, min, .. }
            if foreground == "primary" && background == "card-2" && *min == 3.0)),
        "{e:?}"
    );
}

#[test]
fn build_script_fails_on_out_of_gamut_fixture_token() {
    let out_dir = std::path::Path::new(env!("OUT_DIR"));
    let pkg_build_dir = out_dir.parent().unwrap().parent().unwrap();
    let exe_name = format!("build_script_build{}", std::env::consts::EXE_SUFFIX);
    // The package's build folder keeps the build script of every build this
    // target folder has made, and an older one may predate the check: run the
    // newest, the one this build compiled (or reused, being unchanged since).
    let script = std::fs::read_dir(pkg_build_dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path().join("out").join(&exe_name)))
        .filter_map(|p| {
            let modified = std::fs::metadata(&p).ok()?.modified().ok()?;
            p.is_file().then_some((modified, p))
        })
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, p)| p)
        .unwrap_or_else(|| {
            panic!(
                "expected compiled build_script_build under {}",
                pkg_build_dir.display()
            )
        });

    let root = tempfile::tempdir().unwrap();
    let manifest_dir = root.path().join("crates/theme");
    let tokens_dir = root.path().join("design/tokens");
    let themes_dir = tokens_dir.join("themes");
    let fake_out = root.path().join("out");
    std::fs::create_dir_all(&manifest_dir).unwrap();
    std::fs::create_dir_all(&themes_dir).unwrap();
    std::fs::create_dir_all(&fake_out).unwrap();

    let real_tokens = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../design/tokens");
    std::fs::copy(real_tokens.join("base.json"), tokens_dir.join("base.json")).unwrap();
    std::fs::copy(
        real_tokens.join("agent-palette.json"),
        tokens_dir.join("agent-palette.json"),
    )
    .unwrap();
    for entry in std::fs::read_dir(real_tokens.join("themes")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "json") {
            std::fs::copy(&path, themes_dir.join(path.file_name().unwrap())).unwrap();
        }
    }

    // Corrupt smith-dark.json with an out-of-gamut color token.
    let dark_path = themes_dir.join("smith-dark.json");
    let mut dark: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&dark_path).unwrap()).unwrap();
    dark["colors"]["background"] = serde_json::json!({ "l": 0.7, "c": 0.4, "h": 150.0 });
    std::fs::write(&dark_path, serde_json::to_string_pretty(&dark).unwrap()).unwrap();

    let output = std::process::Command::new(&script)
        .env("CARGO_MANIFEST_DIR", &manifest_dir)
        .env("OUT_DIR", &fake_out)
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "build script unexpectedly succeeded on out-of-gamut token"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("cargo:error="),
        "expected cargo:error= output, got: {stdout}"
    );
}
