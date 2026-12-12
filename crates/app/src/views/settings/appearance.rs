//! The Appearance section: theme, text size, font and side pane text. Every
//! change builds new `AppearanceSettings` and hands them to
//! [`AppearanceState::set_appearance`], which resolves, saves and applies
//! them live.

use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    App, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, TestSupportExt as _, Window,
};
use smithagents_theme::state::{AppearanceSettings, SidePaneText};

use super::radio_group::{
    caption, card_group, next_handle_index, radio_group, segment_group, sync_focus_handles,
    OptionVm, Paint,
};
pub use super::radio_group::{init, SelectNextOption, SelectPreviousOption, RADIO_KEY_CONTEXT};
use super::theme_gallery::{card_content, theme_card_id};
use crate::shell_state::AppearanceState;
use crate::view_models::{
    built_in_themes, font_options, missing_picture_colours, text_scale_label, text_size_presets,
    theme_gallery, GalleryTheme, ThemeCardVm, SIDE_PANE_TEXT_OPTIONS, TEXT_SIZE_PRESETS,
};

/// Element id of the theme gallery (a radio group named "Theme"; its radios
/// are its cards, [`theme_card_id`]).
pub const THEME_OPTIONS_ID: &str = "theme-options";
/// Element id of the text size presets (a radio group named "Text size"; its
/// radios are `0..`).
pub const TEXT_SIZE_ID: &str = "text-size";
/// Element id of the text size in effect ("100%"), at the end of the
/// `Text size` caption's line, above the presets.
pub const TEXT_SIZE_VALUE_ID: &str = "text-size-value";
/// Element id of the `Text size` caption.
pub const TEXT_SIZE_CAPTION_ID: &str = "text-size-caption";
/// Element id of the font choice (a radio group named "Font"; its radios are
/// `0..`).
pub const FONT_OPTIONS_ID: &str = "font-options";
/// Element id of the side pane text choice (a radio group named "Side pane
/// text"; its radios are `0..`).
pub const SIDE_PANE_TEXT_ID: &str = "side-pane-text";

/// Element id of the line under the theme gallery that says what System
/// follows.
pub const THEME_SYSTEM_LINE_ID: &str = "theme-system-line";
/// The line under the theme gallery, for this platform.
pub const SYSTEM_LINE: &str = if cfg!(target_os = "macos") {
    "System follows macOS between Light and Dark."
} else {
    "System follows your computer between Light and Dark."
};

pub const THEME_LABEL: &str = "Theme";
pub const TEXT_SIZE_LABEL: &str = "Text size";
pub const FONT_LABEL: &str = "Font";
pub const SIDE_PANE_TEXT_LABEL: &str = "Side pane text";

pub(super) struct AppearanceSection {
    appearance: Entity<AppearanceState>,
    /// The themes the gallery shows, from the theme set, which never
    /// changes.
    themes: Vec<GalleryTheme>,
    theme_focus: Vec<FocusHandle>,
    text_size_focus: Vec<FocusHandle>,
    font_focus: Vec<FocusHandle>,
    side_pane_text_focus: Vec<FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl AppearanceSection {
    pub(super) fn new(appearance: Entity<AppearanceState>, cx: &mut Context<Self>) -> Self {
        let set = appearance.read(cx).theme_set();
        let themes = built_in_themes(set);
        // Once, as the themes never change: a blank picture never goes unsaid.
        let missing = missing_picture_colours(&set.base.system_pair, &themes);
        if missing > 0 {
            tracing::warn!(missing, "theme pictures without colours");
        }
        let mut section = Self {
            appearance: appearance.clone(),
            themes,
            theme_focus: Vec::new(),
            text_size_focus: Vec::new(),
            font_focus: Vec::new(),
            side_pane_text_focus: Vec::new(),
            _subscriptions: Vec::new(),
        };
        section.sync_focus_handles(cx);
        section
            ._subscriptions
            .push(cx.observe(&appearance, |this, _, cx| {
                this.sync_focus_handles(cx);
                cx.notify();
            }));
        section
    }

    fn sync_focus_handles(&mut self, cx: &mut Context<Self>) {
        let cards = self.gallery(cx).len();
        let fonts = self.appearance.read(cx).theme_set().base.fonts.len();
        sync_focus_handles(&mut self.theme_focus, cards, cx);
        sync_focus_handles(&mut self.text_size_focus, TEXT_SIZE_PRESETS.len(), cx);
        sync_focus_handles(&mut self.font_focus, fonts, cx);
        sync_focus_handles(
            &mut self.side_pane_text_focus,
            SIDE_PANE_TEXT_OPTIONS.len(),
            cx,
        );
    }

    fn change_appearance(
        &mut self,
        change: impl FnOnce(&mut AppearanceSettings),
        cx: &mut Context<Self>,
    ) {
        let mut settings = self.appearance.read(cx).appearance_settings().clone();
        change(&mut settings);
        self.appearance
            .update(cx, |appearance, cx| appearance.set_appearance(settings, cx));
    }

    /// The gallery's cards, the theme in effect chosen.
    fn gallery(&self, cx: &App) -> Vec<ThemeCardVm> {
        let state = self.appearance.read(cx);
        theme_gallery(
            &state.theme_set().base.system_pair,
            &self.themes,
            &state.appearance_settings().theme,
        )
    }

    fn choose_theme(&mut self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.gallery(cx).into_iter().nth(ix) else {
            return;
        };
        tracing::debug!(position = ix, kind = ?card.kind, "theme chosen");
        self.change_appearance(|settings| settings.theme = card.choice, cx);
    }

    fn choose_preset(&mut self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(&(_, scale)) = TEXT_SIZE_PRESETS.get(ix) else {
            return;
        };
        self.appearance
            .update(cx, |appearance, cx| appearance.choose_text_scale(scale, cx));
    }

    fn choose_font(&mut self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) {
        let font = {
            let state = self.appearance.read(cx);
            font_options(state.theme_set(), &state.appearance_settings().font)
                .into_iter()
                .nth(ix)
                .map(|option| option.id)
        };
        let Some(font) = font else {
            return;
        };
        tracing::debug!(%font, "font chosen");
        self.change_appearance(|settings| settings.font = font, cx);
    }

    fn step_theme(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = next_handle_index(&self.theme_focus, false, forward, window) else {
            return;
        };
        tracing::debug!(choice = "Theme", next, "radio group arrow key");
        self.theme_focus[next].focus(window, cx);
        self.choose_theme(next, window, cx);
    }

    fn step_preset(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = next_handle_index(&self.text_size_focus, false, forward, window) else {
            return;
        };
        tracing::debug!(choice = "Text size", next, "radio group arrow key");
        self.text_size_focus[next].focus(window, cx);
        self.choose_preset(next, window, cx);
    }

    fn step_font(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = next_handle_index(&self.font_focus, false, forward, window) else {
            return;
        };
        tracing::debug!(choice = "Font", next, "radio group arrow key");
        self.font_focus[next].focus(window, cx);
        self.choose_font(next, window, cx);
    }

    fn choose_side_pane_text(&mut self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(&(level, _)) = SIDE_PANE_TEXT_OPTIONS.get(ix) else {
            return;
        };
        tracing::debug!(level = %level.code(), "side pane text chosen");
        self.change_appearance(|settings| settings.side_pane_text = level, cx);
    }

    fn step_side_pane_text(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = next_handle_index(&self.side_pane_text_focus, false, forward, window)
        else {
            return;
        };
        tracing::debug!(choice = "Side pane text", next, "radio group arrow key");
        self.side_pane_text_focus[next].focus(window, cx);
        self.choose_side_pane_text(next, window, cx);
    }

    /// The theme gallery under its caption, then the line that says what
    /// System follows.
    fn theme_choice(&self, paint: &Paint, cx: &Context<Self>) -> impl IntoElement {
        let cards = self
            .gallery(cx)
            .into_iter()
            .enumerate()
            .map(|(ix, card)| {
                let option = OptionVm {
                    label: card.label.clone(),
                    selected: card.selected,
                    id: Some(theme_card_id(ix)),
                };
                (option, card_content(&card, paint))
            })
            .collect();
        v_flex()
            .gap_1p5()
            .child(caption(THEME_LABEL, paint))
            .child(card_group(
                THEME_OPTIONS_ID,
                THEME_LABEL,
                cards,
                &self.theme_focus,
                paint,
                Self::choose_theme,
                Self::step_theme,
                cx,
            ))
            .child(
                Label::new(SYSTEM_LINE)
                    .id(THEME_SYSTEM_LINE_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground),
            )
    }

    /// The side pane text choice under its caption, `level` checked.
    fn side_pane_text(
        &self,
        level: SidePaneText,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let levels = radios(
            SIDE_PANE_TEXT_OPTIONS
                .into_iter()
                .map(|(option, label)| (label.to_owned(), option == level)),
        );
        captioned(
            SIDE_PANE_TEXT_LABEL,
            paint,
            segment_group(
                SIDE_PANE_TEXT_ID,
                SIDE_PANE_TEXT_LABEL,
                levels,
                &self.side_pane_text_focus,
                false,
                paint,
                Self::choose_side_pane_text,
                Self::step_side_pane_text,
                cx,
            ),
        )
    }
}

impl Render for AppearanceSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let appearance = self.appearance.read(cx);
        let paint = Paint::new(appearance.native_theme(), cx);
        let set = appearance.theme_set();
        let settings = appearance.appearance_settings();
        let fonts = radios(
            font_options(set, &settings.font)
                .into_iter()
                .map(|option| (option.label, option.selected)),
        );
        let scale = appearance.theme_state().text_scale;
        let presets = radios(
            text_size_presets(scale)
                .into_iter()
                .map(|preset| (preset.label.to_owned(), preset.selected)),
        );
        let scale_text = text_scale_label(scale);

        v_flex()
            .w_full()
            .gap_3()
            .child(self.theme_choice(&paint, cx))
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                caption(TEXT_SIZE_LABEL, &paint)
                                    .id(TEXT_SIZE_CAPTION_ID)
                                    .test_support(),
                            )
                            .child(
                                Label::new(scale_text)
                                    .id(TEXT_SIZE_VALUE_ID)
                                    .flex_none()
                                    .text_sm()
                                    .text_color(paint.foreground),
                            ),
                    )
                    .child(segment_group(
                        TEXT_SIZE_ID,
                        TEXT_SIZE_LABEL,
                        presets,
                        &self.text_size_focus,
                        false,
                        &paint,
                        Self::choose_preset,
                        Self::step_preset,
                        cx,
                    )),
            )
            .child(captioned(
                FONT_LABEL,
                &paint,
                radio_group(
                    FONT_OPTIONS_ID,
                    FONT_LABEL,
                    fonts,
                    &self.font_focus,
                    false,
                    &paint,
                    Self::choose_font,
                    Self::step_font,
                    cx,
                ),
            ))
            .child(self.side_pane_text(settings.side_pane_text, &paint, cx))
    }
}

/// The radios of a choice from each option's label and whether it is the
/// one in effect.
fn radios(options: impl Iterator<Item = (String, bool)>) -> Vec<OptionVm> {
    options
        .map(|(label, selected)| OptionVm {
            label,
            selected,
            id: None,
        })
        .collect()
}

/// A choice under its caption.
fn captioned(label: &'static str, paint: &Paint, choice: impl IntoElement) -> impl IntoElement {
    v_flex()
        .gap_1p5()
        .child(caption(label, paint))
        .child(choice)
}
