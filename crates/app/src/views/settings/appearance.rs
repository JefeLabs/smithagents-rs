//! The Appearance section: theme, text size and font. Every change builds
//! new `AppearanceSettings` and hands them to [`AppearanceState::set_appearance`],
//! which resolves, saves and applies them live.

use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    rems, Context, Entity, FocusHandle, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window,
};
use smithagents_theme::state::AppearanceSettings;

use super::radio_group::{
    caption, next_handle_index, radio_group, segment_group, sync_focus_handles, OptionVm, Paint,
};
pub use super::radio_group::{init, SelectNextOption, SelectPreviousOption, RADIO_KEY_CONTEXT};
use crate::shell_state::AppearanceState;
use crate::view_models::{
    font_options, text_scale_label, text_size_presets, theme_options, TEXT_SIZE_PRESETS,
};

/// Element id of the theme choice (a radio group named "Theme"; its radios
/// are `0..`).
pub const THEME_OPTIONS_ID: &str = "theme-options";
/// Element id of the text size presets (a radio group named "Text size"; its
/// radios are `0..`).
pub const TEXT_SIZE_ID: &str = "text-size";
/// Element id of the text size shown beside the presets ("100%").
pub const TEXT_SIZE_VALUE_ID: &str = "text-size-value";
/// Element id of the font choice (a radio group named "Font"; its radios are
/// `0..`).
pub const FONT_OPTIONS_ID: &str = "font-options";

pub const THEME_LABEL: &str = "Theme";
pub const TEXT_SIZE_LABEL: &str = "Text size";
pub const FONT_LABEL: &str = "Font";

const VALUE_WIDTH_REMS: f32 = 3.5;

pub(super) struct AppearanceSection {
    appearance: Entity<AppearanceState>,
    theme_focus: Vec<FocusHandle>,
    text_size_focus: Vec<FocusHandle>,
    font_focus: Vec<FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl AppearanceSection {
    pub(super) fn new(appearance: Entity<AppearanceState>, cx: &mut Context<Self>) -> Self {
        let mut section = Self {
            appearance: appearance.clone(),
            theme_focus: Vec::new(),
            text_size_focus: Vec::new(),
            font_focus: Vec::new(),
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
        let set = self.appearance.read(cx).theme_set();
        let themes = set.themes.len() + 1;
        let fonts = set.base.fonts.len();
        sync_focus_handles(&mut self.theme_focus, themes, cx);
        sync_focus_handles(&mut self.text_size_focus, TEXT_SIZE_PRESETS.len(), cx);
        sync_focus_handles(&mut self.font_focus, fonts, cx);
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

    fn choose_theme(&mut self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) {
        let choice = {
            let state = self.appearance.read(cx);
            theme_options(state.theme_set(), &state.appearance_settings().theme)
                .into_iter()
                .nth(ix)
                .map(|option| option.choice)
        };
        let Some(choice) = choice else {
            return;
        };
        tracing::debug!(?choice, "theme chosen");
        self.change_appearance(|settings| settings.theme = choice, cx);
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
}

impl Render for AppearanceSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let appearance = self.appearance.read(cx);
        let paint = Paint::new(appearance.native_theme(), cx);
        let set = appearance.theme_set();
        let settings = appearance.appearance_settings();
        let themes = theme_options(set, &settings.theme)
            .into_iter()
            .map(|option| OptionVm {
                label: option.label,
                selected: option.selected,
                id: None,
            })
            .collect();
        let fonts = font_options(set, &settings.font)
            .into_iter()
            .map(|option| OptionVm {
                label: option.label,
                selected: option.selected,
                id: None,
            })
            .collect();
        let scale = appearance.theme_state().text_scale;
        let presets = text_size_presets(scale)
            .into_iter()
            .map(|preset| OptionVm {
                label: preset.label.to_owned(),
                selected: preset.selected,
                id: None,
            })
            .collect();
        let scale_text = text_scale_label(scale);

        v_flex()
            .w_full()
            .gap_3()
            .child(
                v_flex()
                    .gap_1p5()
                    .child(caption(THEME_LABEL, &paint))
                    .child(radio_group(
                        THEME_OPTIONS_ID,
                        THEME_LABEL,
                        themes,
                        &self.theme_focus,
                        false,
                        &paint,
                        Self::choose_theme,
                        Self::step_theme,
                        cx,
                    )),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(caption(TEXT_SIZE_LABEL, &paint))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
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
                            ))
                            .child(
                                Label::new(scale_text)
                                    .id(TEXT_SIZE_VALUE_ID)
                                    .flex_none()
                                    .w(rems(VALUE_WIDTH_REMS))
                                    .text_sm()
                                    .text_color(paint.foreground),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(caption(FONT_LABEL, &paint))
                    .child(radio_group(
                        FONT_OPTIONS_ID,
                        FONT_LABEL,
                        fonts,
                        &self.font_focus,
                        false,
                        &paint,
                        Self::choose_font,
                        Self::step_font,
                        cx,
                    )),
            )
    }
}
