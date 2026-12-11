use smithagents_theme::color::{contrast_ratio, Oklch, OutOfGamut, Srgb};

fn ok(l: f64, c: f64, h: f64) -> Srgb {
    Oklch { l, c, h }.to_srgb().unwrap()
}

#[test]
fn white_and_black() {
    assert_eq!(ok(1.0, 0.0, 0.0).hex(), "#ffffff");
    assert_eq!(ok(0.0, 0.0, 0.0).hex(), "#000000");
}

#[test]
fn red_is_close() {
    let s = ok(0.6279, 0.2577, 29.23);
    assert!(s.r.abs_diff(255) <= 2, "{s:?}");
    assert!(s.g <= 2, "{s:?}");
    assert!(s.b <= 2, "{s:?}");
}

#[test]
fn out_of_gamut() {
    let color = Oklch {
        l: 0.7,
        c: 0.4,
        h: 150.0,
    };
    assert_eq!(color.to_srgb(), Err(OutOfGamut { color }));
}

#[test]
fn css_formatting() {
    assert_eq!(
        Oklch {
            l: 0.72,
            c: 0.12,
            h: 190.0
        }
        .css(),
        "oklch(0.72 0.12 190)"
    );
    assert_eq!(
        Oklch {
            l: 0.5,
            c: 0.0,
            h: 0.0
        }
        .css(),
        "oklch(0.5 0 0)"
    );
}

#[test]
fn contrast() {
    let b = Srgb { r: 0, g: 0, b: 0 };
    let w = Srgb {
        r: 255,
        g: 255,
        b: 255,
    };
    assert!((contrast_ratio(b, w) - 21.0).abs() < 0.01);
    assert_eq!(contrast_ratio(b, w), contrast_ratio(w, b));
    assert_eq!(contrast_ratio(w, w), 1.0);
}

#[test]
fn darken_hsl_scales_the_lightness() {
    let color = Srgb {
        r: 200,
        g: 100,
        b: 50,
    };
    assert_eq!(
        color.darken_hsl(0.2),
        Srgb {
            r: 160,
            g: 80,
            b: 40
        }
    );
    assert_eq!(
        color.darken_hsl(0.1),
        Srgb {
            r: 180,
            g: 90,
            b: 45
        }
    );
    assert_eq!(color.darken_hsl(0.0), color);
    let black = Srgb { r: 0, g: 0, b: 0 };
    assert_eq!(black.darken_hsl(0.2), black);
}

#[test]
fn darken_hsl_by_nothing_is_the_colour_itself() {
    // Each channel the largest (red with green over blue and under it), a
    // light and a dark colour, and a gray: every branch of the HSL round trip.
    let colors = [
        (200, 100, 50),
        (200, 50, 100),
        (60, 220, 90),
        (30, 70, 160),
        (240, 230, 250),
        (10, 20, 15),
        (128, 128, 128),
    ];
    for (r, g, b) in colors {
        let color = Srgb { r, g, b };
        assert_eq!(color.darken_hsl(0.0), color, "{color:?}");
    }
}

#[test]
fn mix_moves_each_channel() {
    let black = Srgb { r: 0, g: 0, b: 0 };
    let white = Srgb {
        r: 255,
        g: 255,
        b: 255,
    };
    assert_eq!(
        black.mix(white, 0.5),
        Srgb {
            r: 128,
            g: 128,
            b: 128
        }
    );
    let a = Srgb {
        r: 10,
        g: 20,
        b: 30,
    };
    let b = Srgb {
        r: 200,
        g: 100,
        b: 50,
    };
    assert_eq!(a.mix(b, 0.0), a);
    assert_eq!(a.mix(b, 1.0), b);
    assert_eq!(a.mix(b, 2.0), b, "t past 1 acts as 1");
}
