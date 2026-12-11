//! OKLCH to sRGB conversion, WCAG 2.x contrast, and darkening and mixing
//! sRGB colors.

use serde::{Deserialize, Serialize};

/// A color in OKLCH. `h` is in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Oklch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
}

/// An 8-bit sRGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Srgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// The OKLCH color cannot be represented in sRGB.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
#[error("oklch color {} is outside the sRGB gamut", .color.css())]
pub struct OutOfGamut {
    pub color: Oklch,
}

const GAMUT_EPSILON: f64 = 0.001;

fn gamma_encode(x: f64) -> f64 {
    if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

fn gamma_decode(x: f64) -> f64 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn quantize(x: f64) -> u8 {
    (gamma_encode(x.clamp(0.0, 1.0)) * 255.0).round() as u8
}

impl Oklch {
    /// Convert to sRGB through OKLab and linear sRGB.
    pub fn to_srgb(self) -> Result<Srgb, OutOfGamut> {
        let (sin, cos) = self.h.to_radians().sin_cos();
        let a = self.c * cos;
        let b = self.c * sin;

        let l_ = self.l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
        let m_ = self.l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
        let s_ = self.l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;
        let (l, m, s) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);

        let r = 4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s;
        let g = -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s;
        let bl = -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s;

        let range = -GAMUT_EPSILON..=1.0 + GAMUT_EPSILON;
        if ![r, g, bl].iter().all(|v| range.contains(v)) {
            return Err(OutOfGamut { color: self });
        }
        Ok(Srgb {
            r: quantize(r),
            g: quantize(g),
            b: quantize(bl),
        })
    }

    /// CSS `oklch(L C H)` with at most 4 decimals per number.
    pub fn css(self) -> String {
        format!(
            "oklch({} {} {})",
            fmt_num(self.l),
            fmt_num(self.c),
            fmt_num(self.h)
        )
    }
}

/// Number formatting shared with `css()`: at most 4 decimals, trailing zeros trimmed.
pub fn fmt_num(x: f64) -> String {
    let s = format!("{x:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".to_string()
    } else {
        s.to_string()
    }
}

impl Srgb {
    /// Lowercase `#rrggbb`.
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// WCAG 2.x relative luminance.
    pub fn relative_luminance(self) -> f64 {
        let ch = |v: u8| gamma_decode(f64::from(v) / 255.0);
        0.2126 * ch(self.r) + 0.7152 * ch(self.g) + 0.0722 * ch(self.b)
    }

    /// HSL lightness times `1 - amount` (`amount` clamped to 0..=1), as
    /// gpui-component's `Colorize::darken` darkens a color.
    pub fn darken_hsl(self, amount: f64) -> Srgb {
        let (h, s, l) = self.hsl();
        Srgb::from_hsl(h, s, l * (1.0 - amount.clamp(0.0, 1.0)))
    }

    /// Each channel `self + (other - self) * t`, rounded (`t` clamped to
    /// 0..=1): `self` at 0, `other` at 1.
    pub fn mix(self, other: Srgb, t: f64) -> Srgb {
        let t = t.clamp(0.0, 1.0);
        let channel = |from: u8, to: u8| {
            let (from, to) = (f64::from(from), f64::from(to));
            (from + (to - from) * t).round() as u8
        };
        Srgb {
            r: channel(self.r, other.r),
            g: channel(self.g, other.g),
            b: channel(self.b, other.b),
        }
    }

    /// `(hue, saturation, lightness)`, each in 0..=1 (the hue as a turn).
    fn hsl(self) -> (f64, f64, f64) {
        let [r, g, b] = [self.r, self.g, self.b].map(|v| f64::from(v) / 255.0);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) / 2.0;
        let d = max - min;
        if d == 0.0 {
            return (0.0, 0.0, l);
        }
        let s = if l > 0.5 {
            d / (2.0 - max - min)
        } else {
            d / (max + min)
        };
        let h = if max == r {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        (h / 6.0, s, l)
    }

    /// The color of `(hue, saturation, lightness)` as [`Srgb::hsl`] gives
    /// them, each channel rounded.
    fn from_hsl(h: f64, s: f64, l: f64) -> Srgb {
        let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        if s == 0.0 {
            let v = channel(l);
            return Srgb { r: v, g: v, b: v };
        }
        let q = if l < 0.5 {
            l * (1.0 + s)
        } else {
            l + s - l * s
        };
        let p = 2.0 * l - q;
        let at = |t: f64| {
            let t = t.rem_euclid(1.0);
            if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 0.5 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            }
        };
        Srgb {
            r: channel(at(h + 1.0 / 3.0)),
            g: channel(at(h)),
            b: channel(at(h - 1.0 / 3.0)),
        }
    }
}

/// WCAG 2.x contrast ratio, symmetric, from 1.0 to 21.0.
pub fn contrast_ratio(a: Srgb, b: Srgb) -> f64 {
    let (la, lb) = (a.relative_luminance(), b.relative_luminance());
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}
