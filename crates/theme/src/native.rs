//! Native (sRGB) view of a theme, for the GPUI shell.

use std::collections::BTreeMap;

use crate::color::{Oklch, OutOfGamut, Srgb};
use crate::regions::RegionColors;
use crate::state::SidePaneText;
use crate::tokens::{Appearance, ThemeSet};

#[derive(Debug, Clone, PartialEq)]
pub struct NativeTheme {
    pub id: String,
    pub name: String,
    pub appearance: Appearance,
    pub colors: BTreeMap<String, Srgb>,
    pub radius_px: f64,
    pub agent_l: f64,
    pub agent_c: f64,
    /// The color of each part of the window, from `colors` unless changed.
    pub regions: RegionColors,
}

impl NativeTheme {
    /// This theme with its side panes' text quieted to `level`
    /// ([`RegionColors::with_side_pane_text`]); its tokens are unchanged.
    pub fn with_side_pane_text(self, level: SidePaneText) -> NativeTheme {
        NativeTheme {
            regions: self.regions.with_side_pane_text(level),
            ..self
        }
    }

    /// The agent color for `hue` (degrees) at this theme's lightness/chroma.
    /// Falls back to a neutral gray of clamped lightness if the combination
    /// is outside the sRGB gamut (a validated set never is).
    pub fn agent_color(&self, hue: f64) -> Srgb {
        Oklch {
            l: self.agent_l,
            c: self.agent_c,
            h: hue,
        }
        .to_srgb()
        .unwrap_or_else(|_| {
            let l = if self.agent_l.is_finite() {
                self.agent_l.clamp(0.0, 1.0)
            } else {
                0.5
            };
            Oklch { l, c: 0.0, h: 0.0 }.to_srgb().unwrap_or(Srgb {
                r: 128,
                g: 128,
                b: 128,
            })
        })
    }
}

impl ThemeSet {
    /// Converts theme `id` to sRGB. Returns `Ok(None)` for an unknown id, or
    /// `Err(OutOfGamut)` if a token is outside the sRGB gamut.
    pub fn native(&self, id: &str) -> Result<Option<NativeTheme>, OutOfGamut> {
        let Some(theme) = self.theme(id) else {
            return Ok(None);
        };
        let mut colors = BTreeMap::new();
        for (name, c) in &theme.colors {
            colors.insert(name.clone(), c.to_srgb()?);
        }
        let regions = RegionColors::from_tokens(&colors, theme.appearance);
        Ok(Some(NativeTheme {
            id: theme.id.clone(),
            name: theme.name.clone(),
            appearance: theme.appearance,
            colors,
            radius_px: self.base.radius_px,
            agent_l: theme.agent.l,
            agent_c: theme.agent.c,
            regions,
        }))
    }
}
