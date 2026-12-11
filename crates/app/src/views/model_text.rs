//! The rules for drawing model output as Markdown: an intent's body, an
//! agent's replies and the person's own messages. No image is fetched
//! ([`no_image`]), and a link opens only over `http` or `https`
//! ([`open_body_link`]).

use std::sync::Arc;

use gpui_kit::{
    App, ClickEvent, ImageCacheError, ImageSource, MouseButton, SharedString, SharedUri, Window,
};

use crate::intent_vm::body_link_opens;

/// A click on a link in model output (Markdown or HTML, text or linked
/// image: the view hands every one here instead of opening it). It opens the
/// URL only when [`body_link_opens`] allows it, for the presses the view
/// itself opens on: a left or middle click, a keyboard click, a tap that is
/// not a long press. Any other link does nothing; the log names its scheme
/// only.
pub(crate) fn open_body_link(url: &SharedString, event: &ClickEvent, _: &mut Window, cx: &mut App) {
    if !opens_a_link(event) {
        return;
    }
    if body_link_opens(url) {
        cx.open_url(url);
    } else {
        let scheme = url::Url::parse(url).map(|url| url.scheme().to_owned());
        tracing::debug!(
            scheme = scheme.as_deref().unwrap_or("none"),
            "a body link that is not http or https was not opened"
        );
    }
}

/// Whether `event` is a press a link opens on: a left or middle click, a
/// keyboard click, a tap that is not a long press.
pub(crate) fn opens_a_link(event: &ClickEvent) -> bool {
    match event {
        ClickEvent::Mouse(click) => {
            matches!(click.up.button, MouseButton::Left | MouseButton::Middle)
        }
        ClickEvent::Keyboard(_) => true,
        ClickEvent::Touch(click) => !click.long_press,
    }
}

/// The source of every image in model output: one that fails at once, so
/// the image draws nothing. The Markdown view would otherwise fetch each
/// image's URL (Markdown `![…](…)` and HTML `<img>` alike) through the app's
/// HTTP client.
pub(crate) fn no_image(_: &SharedUri) -> ImageSource {
    ImageSource::Custom(Arc::new(|_, _| {
        Some(Err(ImageCacheError::Asset(
            "model output loads no images".into(),
        )))
    }))
}
