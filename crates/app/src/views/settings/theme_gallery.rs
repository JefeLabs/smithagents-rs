//! The theme gallery's cards: a small picture of the window in each theme's
//! colours, drawn from its parts, with the theme's name under it.

use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rems, AnyElement, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, TestSupportExt as _,
};
use smithagents_theme::regions::{Part, RegionColors};
use smithagents_theme::tokens::Appearance;

use super::radio_group::Paint;
use crate::theme_adapter::srgb_to_hsla;
use crate::view_models::{PictureVm, ThemeCardVm};

/// A picture's width and height, in rems, so it grows with the text.
const PICTURE_SIZE: (f32, f32) = (4.5, 3.);

/// A part of a card's picture of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PicturePart {
    TitleBar,
    SidePane,
    Chat,
    Rail,
    /// A mark in the chat in the theme's Accent.
    Accent,
    /// One of the person's message bubbles, in the chat.
    Bubble,
}

impl PicturePart {
    /// Every part of the picture.
    pub const ALL: [PicturePart; 6] = [
        PicturePart::TitleBar,
        PicturePart::SidePane,
        PicturePart::Chat,
        PicturePart::Rail,
        PicturePart::Accent,
        PicturePart::Bubble,
    ];

    /// The part of the window whose colour the picture's part paints.
    pub fn part(self) -> Part {
        match self {
            PicturePart::TitleBar => Part::TitleBarBackground,
            PicturePart::SidePane => Part::SidebarBackground,
            PicturePart::Chat => Part::ChatBackground,
            PicturePart::Rail => Part::RailBackground,
            PicturePart::Accent => Part::Accent,
            PicturePart::Bubble => Part::MessageBackground,
        }
    }
}

/// Element id of the gallery's card `ix`, in the gallery's order: the
/// card's radio.
pub fn theme_card_id(ix: usize) -> ElementId {
    ("theme-card", ix).into()
}

/// Element id of `part` of the picture inside a card.
pub fn picture_part_id(part: PicturePart) -> &'static str {
    match part {
        PicturePart::TitleBar => "picture-title-bar",
        PicturePart::SidePane => "picture-side-pane",
        PicturePart::Chat => "picture-chat",
        PicturePart::Rail => "picture-rail",
        PicturePart::Accent => "picture-accent",
        PicturePart::Bubble => "picture-bubble",
    }
}

/// Element id of the half of the System card's picture that shows the
/// `appearance` theme's window.
pub fn picture_half_id(appearance: Appearance) -> &'static str {
    match appearance {
        Appearance::Light => "picture-light",
        Appearance::Dark => "picture-dark",
    }
}

/// The most lines a card's name takes under its picture.
const NAME_LINES: usize = 2;

/// What a card holds: its picture, and the theme's name under it, as wide
/// as the picture: a name longer than that wraps, and only one longer than
/// [`NAME_LINES`] lines is cut short.
pub(super) fn card_content(card: &ThemeCardVm, paint: &Paint) -> AnyElement {
    v_flex()
        .p(rems(0.25))
        .gap(rems(0.25))
        .child(picture(&card.picture))
        .child(
            Label::new(card.label.clone())
                .w(rems(PICTURE_SIZE.0))
                .text_center()
                .line_clamp(NAME_LINES)
                .text_ellipsis()
                .text_xs()
                .text_color(paint.foreground),
        )
        .into_any_element()
}

/// A card's picture: one window, or System's two halves.
fn picture(picture: &PictureVm) -> AnyElement {
    match picture {
        PictureVm::Whole(regions) => window_picture(regions).into_any_element(),
        PictureVm::Halves { light, dark } => h_flex()
            .flex_none()
            .w(rems(PICTURE_SIZE.0))
            .h(rems(PICTURE_SIZE.1))
            .child(half(Appearance::Light, light))
            .child(half(Appearance::Dark, dark))
            .into_any_element(),
    }
}

/// Half of System's picture: the `appearance` theme's whole window, cut to
/// its left half for the light theme and its right half for the dark one,
/// so the two halves read as one window.
fn half(appearance: Appearance, regions: &RegionColors) -> impl IntoElement {
    let window = window_picture(regions).absolute().top_0();
    let window = match appearance {
        Appearance::Light => window.left_0(),
        Appearance::Dark => window.right_0(),
    };
    div()
        .relative()
        .overflow_hidden()
        .flex_none()
        .w(rems(PICTURE_SIZE.0 / 2.))
        .h_full()
        .child(window)
        .id(picture_half_id(appearance))
        .test_support()
}

/// A small window in `regions`' colours: the title bar across the top, the
/// side pane at the left, the rail at the right and the chat between them,
/// holding one of the person's bubbles and a mark in the Accent. No part
/// covers another's top-left corner.
fn window_picture(regions: &RegionColors) -> Div {
    let chat = div()
        .flex_1()
        .p(rems(0.25))
        .flex()
        .flex_col()
        .justify_end()
        .gap(rems(0.125))
        .child(part_box(
            PicturePart::Bubble,
            regions,
            div()
                .self_end()
                .w(rems(1.25))
                .h(rems(0.375))
                .rounded(px(2.)),
        ))
        .child(part_box(
            PicturePart::Accent,
            regions,
            div().w(rems(0.75)).h(rems(0.25)).rounded(px(1.)),
        ));
    v_flex()
        .flex_none()
        .w(rems(PICTURE_SIZE.0))
        .h(rems(PICTURE_SIZE.1))
        .child(part_box(
            PicturePart::TitleBar,
            regions,
            div().flex_none().w_full().h(rems(0.5)),
        ))
        .child(
            h_flex()
                .flex_1()
                .w_full()
                .items_stretch()
                .child(part_box(
                    PicturePart::SidePane,
                    regions,
                    div().flex_none().w(rems(1.125)),
                ))
                .child(part_box(PicturePart::Chat, regions, chat))
                .child(part_box(
                    PicturePart::Rail,
                    regions,
                    div().flex_none().w(rems(0.5)),
                )),
        )
}

/// `base`, laid out by the caller, as the picture's `part`: painted its
/// part's colour in `regions` (nothing for a part the theme has none for).
fn part_box(part: PicturePart, regions: &RegionColors, base: Div) -> impl IntoElement {
    base.when_some(regions.get(part.part()), |this, color| {
        this.bg(srgb_to_hsla(color))
    })
    .id(picture_part_id(part))
    .test_support()
}
