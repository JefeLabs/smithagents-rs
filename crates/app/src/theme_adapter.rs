//! Maps the Smith design tokens onto gpui-component's theme system.
//!
//! Everything except `apply_theme_state`, `apply_framework_theme`,
//! [`system_appearance`], [`observe_system_appearance`] and [`OsAppearance`]
//! is pure; [`region_paint`], [`region_token_paint`], [`part_paint`] and
//! [`token_paint`] only read the framework theme as a fallback. Colors come
//! only from [`NativeTheme`] (its tokens and its parts of the window); there
//! are no literal colors here.
//!
//! Applying a theme is crate-private: only the shell state does it, from the
//! state its `ThemeController` resolves (see [`region_paint`]).

use std::collections::BTreeMap;

use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::theme::{try_parse_color, Theme, ThemeRegistry};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{px, App, Global, Hsla, Rgba, Subscription, Window, WindowAppearance};
use serde::Serialize;
use smithagents_theme::color::{contrast_ratio, Srgb};
use smithagents_theme::native::NativeTheme;
use smithagents_theme::regions::Part;
use smithagents_theme::state::{SidePaneText, ThemeState};
use smithagents_theme::tokens::{Appearance, ThemeSet};

/// gpui-component color key -> where its color comes from. The single
/// mapping table. Every key is a `ThemeConfigColors` serde name in
/// gpui-component 0.11.0.
///
/// A key the framework paints a part of the window with reads that part
/// ([`ColorSource::Part`]), so the framework's own drawing follows the part:
/// the bars, the side panes' list and sidebar, the tab bar, the tabs, every
/// border and the primary color. Every other key reads its token, among them
/// `background` (the Frame background part starts as `card-2`, which
/// `background` is not) and `accent.background` (the Selected row part
/// paints only our selected row).
///
/// Notes: the framework clamps `list.active.background` to 0.2 alpha, so a
/// selected row is fainter than a hovered one; hover therefore uses the weaker
/// `muted` and `list.active.border` (`ring`) marks the selection. `overlay`
/// is not mapped: it needs an alpha no token carries, and it has no fallback
/// color we could derive without a literal.
///
/// The title bar and status bar borders read the bars' own surface (the
/// Title bar background part), so the framework draws no line under or above
/// them.
pub const COLOR_KEY_MAP: &[(&str, ColorSource)] = &[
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

/// Where a key of [`COLOR_KEY_MAP`] takes its color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColorSource {
    /// A Smith design token of the theme.
    Token(&'static str),
    /// A part of the window ([`NativeTheme::regions`]).
    Part(Part),
}

/// A source's color in `native`, or `None` if the theme lacks it.
fn source_color(native: &NativeTheme, source: ColorSource) -> Option<Srgb> {
    match source {
        ColorSource::Token(token) => native.colors.get(token).copied(),
        ColorSource::Part(part) => native.regions.get(part),
    }
}

/// A part of the shell painted with a surface and a text color of its own:
/// two parts of the window ([`region_parts`]), or, for the Settings pane, the
/// base's tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Region {
    /// The center pane: the active chat tab and its content.
    Center,
    /// The left pane: the agents list and the Workspace card.
    LeftPane,
    /// The right dock's panes; the Settings pane is [`Region::Settings`].
    RightPane,
    /// The Settings pane: always the base's `card` and `card-foreground`, so
    /// a theme's side pane colors never make it hard to read.
    Settings,
    TitleBar,
    /// The right activity toolbar (the icon rail).
    Rail,
    TabStrip,
    BottomBar,
}

/// The tokens [`Region::Settings`] paints with: the base's, never a part.
const SETTINGS_TOKENS: (&str, &str) = ("card", "card-foreground");

/// The `(surface, text)` parts a region paints with, or `None` for
/// [`Region::Settings`], which paints with the base's `card` and
/// `card-foreground`. This is the one place the region-to-part mapping lives;
/// the rows of [`COLOR_KEY_MAP`] for the title bar, tab bar, status bar,
/// sidebar and active tab read the same parts.
pub fn region_parts(region: Region) -> Option<(Part, Part)> {
    Some(match region {
        Region::Center => (Part::ChatBackground, Part::ChatText),
        Region::LeftPane | Region::RightPane => (Part::SidebarBackground, Part::SidebarText),
        Region::Settings => return None,
        Region::TitleBar | Region::BottomBar => (Part::TitleBarBackground, Part::TitleBarText),
        Region::Rail => (Part::RailBackground, Part::RailIcon),
        Region::TabStrip => (Part::FrameBackground, Part::FrameText),
    })
}

/// A region's `(surface, text)` colors in `native`, or `None` if the theme
/// lacks one (a validated set never does).
pub fn region_colors(native: &NativeTheme, region: Region) -> Option<(Hsla, Hsla)> {
    match region_parts(region) {
        Some((surface, text)) => Some((part_color(native, surface)?, part_color(native, text)?)),
        None => {
            let (surface, text) = SETTINGS_TOKENS;
            Some((token_color(native, surface)?, token_color(native, text)?))
        }
    }
}

/// The part a view inside `region` reads `token` through, or `None` where it
/// reads the token itself. The one place a token read becomes a part:
/// `border`, `primary` and `primary-foreground` read the Frame border and the
/// Accent parts everywhere; `muted-foreground` reads the side panes' or the
/// tab strip's muted text part there; `accent` reads the Selected row part in
/// the side panes.
pub fn region_token_part(region: Region, token: &str) -> Option<Part> {
    let side_pane = matches!(region, Region::LeftPane | Region::RightPane);
    match token {
        "muted-foreground" if side_pane => Some(Part::SidebarMutedText),
        "muted-foreground" if region == Region::TabStrip => Some(Part::FrameMutedText),
        "border" => Some(Part::FrameBorder),
        "primary" => Some(Part::Accent),
        "primary-foreground" => Some(Part::AccentText),
        "accent" if side_pane => Some(Part::SidebarSelectedRow),
        _ => None,
    }
}

/// A token's color for painting inside `region`: the region's part for it
/// ([`region_token_part`]) or else the token ([`token_paint`]), with
/// [`token_paint`]'s fallback. A view inside a region reads
/// `muted-foreground`, `border`, `primary`, `primary-foreground` and `accent`
/// here, never with [`token_paint`].
pub fn region_token_paint(
    native: Option<&NativeTheme>,
    region: Region,
    token: &str,
    cx: &App,
) -> Hsla {
    match region_token_part(region, token) {
        Some(part) => part_paint(native, part, cx),
        None => token_paint(native, token, cx),
    }
}

/// A part's color in `native` as a GPUI color, or `None` if the theme lacks
/// it.
pub fn part_color(native: &NativeTheme, part: Part) -> Option<Hsla> {
    native.regions.get(part).map(srgb_to_hsla)
}

/// A part's color for painting: from `native`, or, without a native theme
/// (never in the app), the framework theme's foreground, as [`token_paint`].
pub fn part_paint(native: Option<&NativeTheme>, part: Part, cx: &App) -> Hsla {
    native
        .and_then(|native| part_color(native, part))
        .unwrap_or_else(|| cx.theme().foreground)
}

/// A region's `(surface, text)` for painting ([`region_colors`]): its two
/// parts, or the base's tokens for the Settings pane.
///
/// Without a native theme (never in the app; the shell always has one) it
/// falls back to the framework theme's base colors and logs once.
///
/// The native theme the views read here (`ShellState::native_theme`) and the
/// theme gpui-component paints with are two copies of one choice, and the
/// shell state's `ThemeController` decides it. They change together (except
/// that a side pane text change rebuilds the native theme alone), only
/// inside the shell state, only from a state that controller resolved: a
/// settings change (`ShellState::set_appearance`) or an OS appearance change
/// (`ShellState::set_system_appearance`). Nothing else applies a theme.
/// Whatever must follow the theme (the web tabs) reads
/// `ShellState::theme_state()` and observes `ShellEvent::ThemeChanged`; it
/// never applies a theme itself.
pub fn region_paint(native: Option<&NativeTheme>, region: Region, cx: &App) -> (Hsla, Hsla) {
    native
        .and_then(|native| region_colors(native, region))
        .unwrap_or_else(|| {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| {
                tracing::debug!(
                    ?region,
                    "no native theme; painting the region with the framework colors"
                );
            });
            let theme = cx.theme();
            (theme.background, theme.foreground)
        })
}

/// Applies `state` to gpui-component's theme ([`apply_theme_state`]) and
/// returns the native theme the views must paint with
/// ([`native_theme_for`]), its side panes' text quieted to `side_pane_text`.
/// The toolkit's theme never takes that level: its colors come from the
/// themes as they are. Only the shell state calls it, and it records the
/// native theme in the same update, so the two copies never disagree.
pub(crate) fn apply_framework_theme(
    set: &ThemeSet,
    state: &ThemeState,
    side_pane_text: SidePaneText,
    cx: &mut App,
) -> Option<NativeTheme> {
    apply_theme_state(set, state, cx);
    native_theme_for(set, state).map(|native| native.with_side_pane_text(side_pane_text))
}

/// The native theme `state` names, or, for an unknown id, the system pair's
/// theme for `state.appearance` (the fallback `apply_theme_state` uses).
pub fn native_theme_for(set: &ThemeSet, state: &ThemeState) -> Option<NativeTheme> {
    let resolved = set.native(&state.theme).ok().flatten();
    if resolved.is_some() {
        return resolved;
    }
    let pair = &set.base.system_pair;
    let fallback = match state.appearance {
        Appearance::Dark => &pair.dark,
        Appearance::Light => &pair.light,
    };
    set.native(fallback).ok().flatten()
}

/// The base font size gpui-component uses at text scale 1.0, in pixels. The
/// window's rem size follows `Theme::font_size`, so scaling it scales text.
const BASE_FONT_SIZE_PX: f32 = 16.0;
/// gpui-component's default monospace size, scaled alongside the base size.
const BASE_MONO_FONT_SIZE_PX: f32 = 13.0;

#[derive(Serialize)]
struct SetJson {
    name: &'static str,
    themes: Vec<ConfigJson>,
}

#[derive(Serialize)]
struct ConfigJson {
    name: String,
    mode: &'static str,
    radius: usize,
    highlight: serde_json::Value,
    colors: BTreeMap<&'static str, String>,
}

/// A gpui-component `ThemeSet` JSON document with one config per Smith theme
/// (`name` is the theme id). Deterministic: same set, same bytes.
///
/// # Errors
/// Returns an error if JSON serialization of the theme set fails.
pub fn theme_set_json(set: &ThemeSet) -> Result<String, serde_json::Error> {
    let themes = set
        .themes
        .iter()
        .filter_map(|t| set.native(&t.id).ok().flatten())
        .map(|native| {
            Ok(ConfigJson {
                name: native.id.clone(),
                mode: match native.appearance {
                    Appearance::Dark => "dark",
                    Appearance::Light => "light",
                },
                radius: native.radius_px.max(0.0).round() as usize,
                highlight: highlight_json(&native)?,
                colors: COLOR_KEY_MAP
                    .iter()
                    .filter_map(|(key, source)| Some((*key, source_color(&native, *source)?.hex())))
                    .collect(),
            })
        })
        .collect::<Result<Vec<_>, serde_json::Error>>()?;
    serde_json::to_string_pretty(&SetJson {
        name: "SmithAgents",
        themes,
    })
}

/// The framework's default syntax colors for the theme's mode, with the
/// editor background and foreground taken from our tokens. Emitting it in the
/// config makes `apply_config` switch syntax colors together with the mode
/// (it otherwise leaves the previous highlight theme in place).
fn highlight_json(native: &NativeTheme) -> Result<serde_json::Value, serde_json::Error> {
    let base = match native.appearance {
        Appearance::Dark => HighlightTheme::default_dark(),
        Appearance::Light => HighlightTheme::default_light(),
    };
    let mut style = base.style.clone();
    let color = |token: &str| {
        native
            .colors
            .get(token)
            .and_then(|c| try_parse_color(&c.hex()).ok())
    };
    style.editor_background = color("background");
    style.editor_foreground = color("foreground");
    serde_json::to_value(&style)
}

/// The agent accent color for `hue` (degrees) in `native`.
pub fn agent_accent(native: &NativeTheme, hue: f32) -> Srgb {
    native.agent_color(f64::from(hue))
}

/// Of `a` and `b`, the one with more contrast on `on` (`a` on a tie).
pub fn more_readable(on: Srgb, a: Srgb, b: Srgb) -> Srgb {
    if contrast_ratio(b, on) > contrast_ratio(a, on) {
        b
    } else {
        a
    }
}

/// The text color for an agent's initial drawn on its `accent` color: the
/// more readable of the theme's `center-pane-foreground` (light on dark
/// themes) and `background` (dark on dark themes). `None` if the theme lacks
/// either token (a validated set never does).
pub fn initial_text_color(native: &NativeTheme, accent: Srgb) -> Option<Srgb> {
    let light_or_dark = native.colors.get("center-pane-foreground")?;
    let other = native.colors.get("background")?;
    Some(more_readable(accent, *light_or_dark, *other))
}

/// A token's color in `native` as a GPUI color, or `None` if the theme lacks
/// it.
pub fn token_color(native: &NativeTheme, token: &str) -> Option<Hsla> {
    native.colors.get(token).copied().map(srgb_to_hsla)
}

/// A token's color for painting: from `native`, or, without a native theme
/// (never in the app), the framework theme's foreground.
pub fn token_paint(native: Option<&NativeTheme>, token: &str, cx: &App) -> Hsla {
    native
        .and_then(|native| token_color(native, token))
        .unwrap_or_else(|| cx.theme().foreground)
}

/// A token color as a GPUI color. The one place an [`Srgb`] becomes an
/// [`Hsla`], so views never build colors themselves.
pub fn srgb_to_hsla(color: Srgb) -> Hsla {
    let channel = |v: u8| f32::from(v) / 255.0;
    Rgba {
        r: channel(color.r),
        g: channel(color.g),
        b: channel(color.b),
        a: 1.0,
    }
    .into()
}

pub fn appearance_from_window(appearance: WindowAppearance) -> Appearance {
    match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Appearance::Dark,
        WindowAppearance::Light | WindowAppearance::VibrantLight => Appearance::Light,
    }
}

/// The OS light/dark appearance.
pub fn system_appearance(cx: &App) -> Appearance {
    appearance_from_window(cx.window_appearance())
}

/// Calls `callback` with the new appearance whenever the OS appearance
/// changes for `window`. Keep the returned subscription alive.
pub fn observe_system_appearance(
    window: &Window,
    mut callback: impl FnMut(Appearance, &mut App) + 'static,
) -> Subscription {
    window.observe_window_appearance(move |window, cx| {
        callback(appearance_from_window(window.appearance()), cx);
    })
}

/// Called with the OS appearance each time it changes.
pub type AppearanceListener = Box<dyn FnMut(Appearance, &mut App)>;

/// Where the shell learns the OS light/dark appearance. The app uses
/// [`OsAppearance`]. A headless test window's appearance cannot be changed
/// from outside GPUI (its `simulate_appearance_change` is crate-private), so
/// tests inject a fake through `ShellOptions::system_appearance`.
pub trait SystemAppearanceSource {
    /// The appearance now.
    fn current(&self, cx: &App) -> Appearance;
    /// Calls `listener` on every change seen by `window`, until the returned
    /// subscription is dropped.
    fn observe(&self, window: &Window, listener: AppearanceListener) -> Subscription;
}

/// The real OS appearance ([`system_appearance`],
/// [`observe_system_appearance`]).
pub struct OsAppearance;

impl SystemAppearanceSource for OsAppearance {
    fn current(&self, cx: &App) -> Appearance {
        system_appearance(cx)
    }

    fn observe(&self, window: &Window, listener: AppearanceListener) -> Subscription {
        observe_system_appearance(window, listener)
    }
}

/// Marks that the generated theme set is registered.
struct ThemesRegistered;
impl Global for ThemesRegistered {}

fn register_themes(set: &ThemeSet, cx: &mut App) {
    if cx.has_global::<ThemesRegistered>() {
        return;
    }
    let json = match theme_set_json(set) {
        Ok(json) => json,
        // Fixed sentences: an error's text is not logged.
        Err(_) => {
            tracing::error!("cannot serialize the Smith themes");
            return;
        }
    };
    if ThemeRegistry::global_mut(cx)
        .load_themes_from_str(&json)
        .is_err()
    {
        tracing::error!("cannot register the Smith themes");
        return;
    }
    cx.set_global(ThemesRegistered);
}

/// Registers the Smith themes (once) and applies the one `state` names.
///
/// An unknown theme id falls back to the system pair's theme for
/// `state.appearance`. Both of the framework's mode slots are set from the
/// set's system pair, so a later `Theme::change` or `sync_system_appearance`
/// still lands on a Smith theme. An unknown font id resets to the first font.
/// The base font size is 16px (mono 13px) times `state.text_scale` (1.0 when
/// not finite); gpui-component's `Root` sets the window rem size from
/// `Theme::font_size` every frame, so that scales text. Needs a running GPUI
/// app, so it is checked by launching, not unit tests.
pub(crate) fn apply_theme_state(set: &ThemeSet, state: &ThemeState, cx: &mut App) {
    register_themes(set, cx);
    let pair = &set.base.system_pair;
    let fallback = match state.appearance {
        Appearance::Dark => &pair.dark,
        Appearance::Light => &pair.light,
    };
    let (chosen, dark, light) = {
        let themes = ThemeRegistry::global(cx).themes();
        (
            themes
                .get(state.theme.as_str())
                .or_else(|| themes.get(fallback.as_str()))
                .cloned(),
            themes.get(pair.dark.as_str()).cloned(),
            themes.get(pair.light.as_str()).cloned(),
        )
    };
    let Some(chosen) = chosen else {
        tracing::error!("theme {} is not registered", state.theme);
        return;
    };
    let font = set
        .base
        .fonts
        .iter()
        .find(|f| f.id == state.font)
        .or_else(|| set.base.fonts.first());
    let scale = if state.text_scale.is_finite() {
        state.text_scale as f32
    } else {
        1.0
    };
    Theme::update(cx, |theme| {
        if let Some(dark) = dark {
            theme.dark_theme = dark;
        }
        if let Some(light) = light {
            theme.light_theme = light;
        }
        // When the mode is unchanged, `Theme::update` may reload the mode's
        // config over our edits below (mod.rs, "installed_by_edit"). That is
        // safe only while the generated configs carry no `font.*` keys, which
        // `theme_set_json` guarantees.
        theme.apply_config(&chosen);
        if let Some(font) = font {
            theme.font_family = font.native_sans.clone().into();
            theme.mono_font_family = font.native_mono.clone().into();
        }
        theme.font_size = px(BASE_FONT_SIZE_PX * scale);
        theme.mono_font_size = px(BASE_MONO_FONT_SIZE_PX * scale);
    });
}
