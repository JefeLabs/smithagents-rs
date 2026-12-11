//! Headless checks that the color of each part of the window
//! (`smithagents_theme::regions`) matches what the shell paints with today.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::ui::{open_shell_options, FakeAppearance};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{Entity, TestAppContext};
use smithagents_app::model::ShellModel;
use smithagents_app::shell::{Shell, ShellOptions};
use smithagents_theme::color::Srgb;
use smithagents_theme::regions::Part;
use smithagents_theme::tokens::Appearance;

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
