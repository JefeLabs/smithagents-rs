//! The start page's New form: a Workspace's name, where it runs, and
//! `Create Workspace` and `Cancel`. The page holds it while it is open
//! ([`WorkspacesPage::open_form`]) and draws it in place of its
//! `New Workspace` button.
//!
//! Where it runs is the line `This computer`: this version makes local
//! Workspaces only. Enter in the name field is `Create Workspace`. The name
//! is checked first ([`validate_name`]): a refusal shows under the field and
//! nothing is sent; else the page says [`PageEvent::Create`] and the root
//! creates the Workspace. Why that failed shows under the buttons
//! ([`WorkspacesPage::form_failed`]).
//!
//! Escape in the form closes it ([`CloseForm`]). The text box handles
//! Escape and passes it on, so the form binds it in [`FORM_KEY_CONTEXT`],
//! deeper than the page's: Escape closes the form and leaves the page; the
//! next one closes the page.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AppContext as _, Context, ElementId, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, Window,
};

use super::{PageEvent, WorkspacesPage};
use crate::views::pane_heading;
use crate::workspace_vm::{
    validate_name, CANCEL_LABEL, CREATE_LABEL, NAME_LABEL, NEW_WORKSPACE_LABEL, THIS_COMPUTER,
    WHERE_LABEL,
};

gpui_kit::actions!(
    smithagents_app,
    [
        /// Close the start page's New form: the page stays.
        CloseForm,
    ]
);

/// Key context of the form, for its key bindings (Escape closes it, see
/// [`crate::app_root::init`]).
pub const FORM_KEY_CONTEXT: &str = "WorkspaceForm";
/// Element id of the form.
pub const FORM_ID: &str = "workspace-form";
/// Element id of the form's title, `New Workspace`.
pub const FORM_TITLE_ID: &str = "workspace-form-title";
/// Element id of the name field.
pub const NAME_INPUT_ID: &str = "workspace-name";
/// Element id of the sentence under the name field (a status; absent when
/// the name was not refused).
pub const NAME_ERROR_ID: &str = "workspace-name-error";
/// Element id of the line that says where the Workspace runs.
pub const WHERE_ID: &str = "workspace-where";
/// Element id of `Create Workspace`.
pub const CREATE_ID: &str = "workspace-create";
/// Element id of the form's `Cancel`.
pub const CANCEL_FORM_ID: &str = "workspace-form-cancel";
/// Element id of why the last create failed, under the buttons (a status;
/// absent when there is nothing to say).
pub const FORM_ERROR_ID: &str = "workspace-form-error";

/// The New form while it is open.
pub(super) struct NewForm {
    name: Entity<InputState>,
    /// The sentence under the name field.
    name_error: Option<&'static str>,
    /// Why the last create failed.
    error: Option<String>,
    _name_events: Subscription,
}

impl NewForm {
    /// An empty form; Enter in its name field is Create.
    pub(super) fn new(window: &mut Window, cx: &mut Context<WorkspacesPage>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let name_events =
            cx.subscribe_in(
                &name,
                window,
                |page, _, event: &InputEvent, _, cx| match event {
                    InputEvent::PressEnter { .. } => page.submit_form(cx),
                    InputEvent::Change => page.name_changed(cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            );
        Self {
            name,
            name_error: None,
            error: None,
            _name_events: name_events,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<WorkspacesPage>) {
        self.name.update(cx, |name, cx| name.focus(window, cx));
    }

    pub(super) fn set_error(&mut self, text: String) {
        self.error = Some(text);
    }

    pub(super) fn render(&self, cx: &Context<WorkspacesPage>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, foreground, muted, danger) = (
            theme.border,
            theme.foreground,
            theme.muted_foreground,
            theme.danger,
        );
        v_flex()
            .id(FORM_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(NEW_WORKSPACE_LABEL)
            .key_context(FORM_KEY_CONTEXT)
            .on_action(cx.listener(|page, _: &CloseForm, _, cx| page.close_form(cx)))
            .w_full()
            .gap_3()
            .p_4()
            .rounded_md()
            .border_1()
            .border_color(border)
            .child(pane_heading(FORM_TITLE_ID, NEW_WORKSPACE_LABEL, foreground))
            .child(
                v_flex()
                    .gap_1p5()
                    .child(caption(NAME_LABEL, muted))
                    .child(
                        Input::new(&self.name)
                            .id(NAME_INPUT_ID)
                            .aria_label(NAME_LABEL)
                            .small(),
                    )
                    // The input has no way to point at its error, so the line
                    // is a status that announces itself.
                    .when_some(self.name_error, |this, text| {
                        this.child(status(NAME_ERROR_ID, text, danger))
                    }),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(caption(WHERE_LABEL, muted))
                    .child(Label::new(THIS_COMPUTER).id(WHERE_ID).text_sm()),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new(CANCEL_FORM_ID)
                            .label(CANCEL_LABEL)
                            .outline()
                            .small()
                            .on_click(cx.listener(|page, _, _, cx| page.close_form(cx))),
                    )
                    .child(
                        Button::new(CREATE_ID)
                            .label(CREATE_LABEL)
                            .primary()
                            .small()
                            .on_click(cx.listener(|page, _, _, cx| page.submit_form(cx))),
                    ),
            )
            .when_some(self.error.clone(), |this, text| {
                this.child(status(FORM_ERROR_ID, text, danger))
            })
    }
}

impl WorkspacesPage {
    /// Checks the typed name: a refusal shows under the field; else the
    /// page says [`PageEvent::Create`] with the name trimmed.
    pub(super) fn submit_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut() else {
            return;
        };
        let typed = form.name.read(cx).value();
        form.error = None;
        match validate_name(&typed) {
            Ok(name) => {
                form.name_error = None;
                tracing::debug!("create, from the start page");
                cx.emit(PageEvent::Create { name });
            }
            Err(text) => {
                tracing::debug!(%text, "the name is refused");
                form.name_error = Some(text);
            }
        }
        cx.notify();
    }

    /// A refusal goes once the name changes.
    fn name_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            if form.name_error.take().is_some() {
                cx.notify();
            }
        }
    }
}

/// The small muted text over a field.
fn caption(text: &'static str, color: Hsla) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(text)
}

/// A line that announces itself, in `color`.
fn status(id: &'static str, text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    let text = text.into();
    div()
        .id(ElementId::from(id))
        .role(Role::Status)
        .test_support()
        .aria_label(text.clone())
        .text_xs()
        .text_color(color)
        .child(text)
}
