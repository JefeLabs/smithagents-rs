//! Shared radio-group widget and theme paint palette for Settings sections.

use gpui_kit::base::Radio;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, App, Context, Div, ElementId, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Pixels, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window,
};
use smithagents_theme::native::NativeTheme;

use crate::theme_adapter::{region_paint, region_token_paint, Region};

gpui_kit::actions!(
    smithagents_settings,
    [
        /// Move to the option before the focused one in a settings radio
        /// group (the last after the first) and select it.
        SelectPreviousOption,
        /// Move to the option after the focused one in a settings radio group
        /// (the first after the last) and select it.
        SelectNextOption,
    ]
);

/// Key context of a settings radio group, for its arrow keys.
pub const RADIO_KEY_CONTEXT: &str = "SettingsRadioGroup";

/// Registers the radio groups' arrow keys.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPreviousOption, Some(RADIO_KEY_CONTEXT)),
        KeyBinding::new("left", SelectPreviousOption, Some(RADIO_KEY_CONTEXT)),
        KeyBinding::new("down", SelectNextOption, Some(RADIO_KEY_CONTEXT)),
        KeyBinding::new("right", SelectNextOption, Some(RADIO_KEY_CONTEXT)),
    ]);
}

/// One option of a radio group: its label, whether it is selected and, when
/// the option has a name of its own, its element id (else its position).
pub(super) struct OptionVm {
    pub(super) label: String,
    pub(super) selected: bool,
    pub(super) id: Option<ElementId>,
}

/// The colors one frame of a settings view paints with, all from the theme:
/// the Settings pane's region, which keeps the base's surface and text, and
/// the parts its tokens read there (the Accent for `primary`).
pub(super) struct Paint {
    pub(super) surface: Hsla,
    pub(super) foreground: Hsla,
    pub(super) muted_foreground: Hsla,
    pub(super) destructive: Hsla,
    pub(super) border: Hsla,
    pub(super) primary: Hsla,
    pub(super) primary_foreground: Hsla,
    pub(super) input: Hsla,
    pub(super) ring: Hsla,
    pub(super) radius: Pixels,
}

impl Paint {
    pub(super) fn new(native: Option<&NativeTheme>, cx: &App) -> Self {
        let (surface, foreground) = region_paint(native, Region::Settings, cx);
        let token = |name: &str| region_token_paint(native, Region::Settings, name, cx);
        Self {
            surface,
            foreground,
            muted_foreground: token("muted-foreground"),
            destructive: token("destructive"),
            border: token("border"),
            primary: token("primary"),
            primary_foreground: token("primary-foreground"),
            input: token("input"),
            ring: token("ring"),
            radius: cx.theme().radius,
        }
    }
}

/// A field's visible caption (its accessible name is on the control).
pub(super) fn caption(text: &'static str, paint: &Paint) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(paint.muted_foreground)
        .child(text)
}

/// Keeps `handles` sized to `count` tab-stop focus handles (called during
/// initialization and state/model updates, never inside `render()`).
pub(super) fn sync_focus_handles(handles: &mut Vec<FocusHandle>, count: usize, cx: &mut App) {
    handles.truncate(count);
    while handles.len() < count {
        handles.push(cx.focus_handle().tab_stop(true));
    }
}

/// Computes the wrapped next focus index for arrow-key navigation in a radio
/// group without borrowing `V`.
pub(super) fn next_handle_index(
    handles: &[FocusHandle],
    disabled: bool,
    forward: bool,
    window: &Window,
) -> Option<usize> {
    if disabled || handles.is_empty() {
        return None;
    }
    let count = handles.len();
    let current = handles
        .iter()
        .position(|handle| handle.is_focused(window))?;
    Some(if forward {
        (current + 1) % count
    } else {
        (current + count - 1) % count
    })
}

/// What every settings radio group shares: `base`, laid out by the caller,
/// holding `radios`, with its id, its role and accessible name, and the
/// arrow keys of its key context.
fn group<V: 'static>(
    base: Div,
    id: impl Into<ElementId>,
    label: &'static str,
    radios: Vec<Radio>,
    on_step: fn(&mut V, bool, &mut Window, &mut Context<V>),
    cx: &Context<V>,
) -> impl IntoElement {
    base.id(id)
        .role(Role::RadioGroup)
        .test_support()
        .aria_label(label)
        .key_context(RADIO_KEY_CONTEXT)
        .on_action(
            cx.listener(move |this, _: &SelectPreviousOption, window, cx| {
                on_step(this, false, window, cx)
            }),
        )
        .on_action(cx.listener(move |this, _: &SelectNextOption, window, cx| {
            on_step(this, true, window, cx)
        }))
        .children(radios)
}

/// One option of a group, `ix` of `count`: its Tab stop, whether it is
/// checked, its accessible name, its place in the group and the choice it
/// makes. The caller draws it.
fn option_radio<V: 'static>(
    option: &OptionVm,
    (ix, count): (usize, usize),
    handle: &FocusHandle,
    disabled: bool,
    entity: WeakEntity<V>,
    on_choose: fn(&mut V, usize, &mut Window, &mut Context<V>),
) -> Radio {
    Radio::new(option.id.clone().unwrap_or_else(|| ix.into()))
        .track_focus(handle)
        .checked(option.selected)
        .disabled(disabled)
        .styles(|styles| styles.disabled(|style| style.opacity(0.5)))
        .accessibility_label(option.label.clone())
        .set_position(ix + 1, count)
        .on_change(move |_, _, window, cx| {
            let _ = entity.update(cx, |this, cx| on_choose(this, ix, window, cx));
        })
}

/// Draws a radio group named `label` at `id` with one Tab stop per option and
/// arrow keys between them.
#[allow(clippy::too_many_arguments)]
pub(super) fn radio_group<V: 'static>(
    id: impl Into<ElementId>,
    label: &'static str,
    options: Vec<OptionVm>,
    handles: &[FocusHandle],
    disabled: bool,
    paint: &Paint,
    on_choose: fn(&mut V, usize, &mut Window, &mut Context<V>),
    on_step: fn(&mut V, bool, &mut Window, &mut Context<V>),
    cx: &Context<V>,
) -> impl IntoElement {
    let count = options.len();
    let entity = cx.entity().downgrade();
    let radios = options
        .into_iter()
        .zip(handles)
        .enumerate()
        .map(|(ix, (option, handle))| {
            let ring = paint.ring;
            let position = (ix, count);
            option_radio(
                &option,
                position,
                handle,
                disabled,
                entity.clone(),
                on_choose,
            )
            .flex()
            .items_center()
            .gap_2()
            .px_1()
            .py_0p5()
            .rounded(paint.radius)
            .border_1()
            .border_color(paint.surface)
            .focus_visible(move |style| style.border_color(ring))
            .child(radio_indicator(option.selected, paint))
            .child(
                Label::new(option.label)
                    .text_sm()
                    .text_color(paint.foreground),
            )
        })
        .collect();
    group(v_flex().gap_0p5(), id, label, radios, on_step, cx)
}

/// Draws a radio group named `label` at `id` as a row of bordered labels
/// that wraps when the pane is narrow: the checked one is outlined in
/// `paint.primary`, the others in `paint.border`. Tab stops and arrow keys
/// as [`radio_group`]'s.
#[allow(clippy::too_many_arguments)]
pub(super) fn segment_group<V: 'static>(
    id: impl Into<ElementId>,
    label: &'static str,
    options: Vec<OptionVm>,
    handles: &[FocusHandle],
    disabled: bool,
    paint: &Paint,
    on_choose: fn(&mut V, usize, &mut Window, &mut Context<V>),
    on_step: fn(&mut V, bool, &mut Window, &mut Context<V>),
    cx: &Context<V>,
) -> impl IntoElement {
    let count = options.len();
    let entity = cx.entity().downgrade();
    let radios = options
        .into_iter()
        .zip(handles)
        .enumerate()
        .map(|(ix, (option, handle))| {
            let ring = paint.ring;
            let outline = if option.selected {
                paint.primary
            } else {
                paint.border
            };
            let position = (ix, count);
            option_radio(
                &option,
                position,
                handle,
                disabled,
                entity.clone(),
                on_choose,
            )
            .px_1p5()
            .py_0p5()
            .rounded(paint.radius)
            .border_1()
            .border_color(outline)
            .focus_visible(move |style| style.border_color(ring))
            .child(
                Label::new(option.label)
                    .text_sm()
                    .text_color(paint.foreground),
            )
        })
        .collect();
    group(h_flex().flex_wrap().gap_1(), id, label, radios, on_step, cx)
}

fn radio_indicator(checked: bool, paint: &Paint) -> impl IntoElement {
    div()
        .flex_none()
        .size(rems(1.))
        .rounded_full()
        .border_1()
        .border_color(if checked { paint.primary } else { paint.input })
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |this| {
            this.bg(paint.primary).child(
                div()
                    .size(rems(0.375))
                    .rounded_full()
                    .bg(paint.primary_foreground),
            )
        })
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use smithagents_theme::color::Srgb;
    use smithagents_theme::regions::Part;
    use smithagents_theme::tokens::ThemeSet;

    use super::Paint;
    use crate::theme_adapter::srgb_to_hsla;

    #[gpui_kit::test]
    fn the_settings_pane_keeps_the_bases_surface_and_text(cx: &mut TestAppContext) {
        let mut native = ThemeSet::embedded().native("smith-dark").unwrap().unwrap();
        // The side panes' surface and text of their own, none of them a
        // token's.
        let pane = Srgb { r: 1, g: 2, b: 3 };
        let text = Srgb { r: 4, g: 5, b: 6 };
        let muted = Srgb { r: 7, g: 8, b: 9 };
        for color in [pane, text, muted] {
            assert!(!native.colors.values().any(|token| *token == color));
        }
        native.regions.set(Part::SidebarBackground, pane);
        native.regions.set(Part::SidebarText, text);
        native.regions.set(Part::SidebarMutedText, muted);
        let card = srgb_to_hsla(native.colors["card"]);
        let card_text = srgb_to_hsla(native.colors["card-foreground"]);
        let muted_token = srgb_to_hsla(native.colors["muted-foreground"]);
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let paint = Paint::new(Some(&native), cx);
            assert_eq!(paint.surface, card, "the pane's surface");
            assert_eq!(paint.foreground, card_text, "its text");
            assert_eq!(paint.muted_foreground, muted_token, "its muted text");
        });
    }
}
