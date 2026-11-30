//! The start page's two forms, one open at a time
//! ([`WorkspacesPage::open_form`], [`WorkspacesPage::open_edit`]), drawn in
//! place of the page's `New Workspace` button:
//!
//! - The New form: a Workspace's name, its `Runtime` (a choice:
//!   `This computer`, selected, or `Another machine, over SSH`), the SSH
//!   fields for the second, and `Create Workspace` and `Cancel`.
//! - The Edit form of a Workspace: `Edit <name>`, its name filled in, its
//!   runtime as a line, `Runtime: <choice>` (a Workspace never moves to
//!   another kind of runtime), the SSH fields filled in for one on another
//!   machine, and `Save` and `Cancel`.
//!
//! The SSH fields, in the design's order: `SSH destination` (placeholder
//! `user@host`), `SSH port` (blank: SSH decides), `Folder on that machine`
//! (`~/.smithagents`), then `Connection`: HTTPS (selected) with its
//! `HTTPS port` (7443), or always an SSH port-forward; with HTTPS, under
//! `Advanced`, the `Listen address` (`0.0.0.0`) and the `Address this
//! computer connects to` (blank: the SSH host). Each has the design's text
//! under it where the design gives one.
//!
//! Enter in any field is the primary button. Every field shown is checked
//! ([`validate_name`] for the name, the same check for both forms, and the
//! checks of [`crate::workspace_vm`] for the SSH fields, each the client's
//! own rule): each refusal shows under its field, and nothing is sent while
//! one shows; else the page says [`PageEvent::Create`] or
//! [`PageEvent::Edit`] and the root acts. A refusal goes once its field
//! changes. Why the root's create or save failed shows under the buttons
//! ([`WorkspacesPage::form_failed`]). A field that is not shown is not
//! checked: with the port-forward chosen, the HTTPS port and the Advanced
//! fields give what they hold when it passes, else what the form started
//! with.
//!
//! The form can be taller than the page, which scrolls: each part of it
//! that holds a place the focus can be (a field with its caption, its text
//! and its refusal; a choice with its text; the buttons) is scrolled into
//! view when the keyboard moves the focus into it (Tab, Shift-Tab), and a
//! refused submit gives the focus to the first field refused and scrolls
//! it, its refusal with it, into view ([`WorkspacesPage::reveal`]). A form
//! just shown is scrolled to its name field once, however it was opened
//! (Edit chosen with the pointer from a row far down opens it out of view).
//! Otherwise a focus the mouse moves, or the window becoming active again,
//! scrolls nothing.
//!
//! The two choices are radio groups drawn on gpui-base's `Radio`, as the
//! Settings pane's are: each says its place in the group, and the group
//! says it runs top to bottom. Each choice is a Tab stop; Enter or Space
//! chooses the focused one, and the arrow keys move the focus to the other
//! one and choose it, with the Settings pane's actions and key context
//! ([`SelectPreviousOption`], [`SelectNextOption`], [`RADIO_KEY_CONTEXT`]).
//!
//! Escape in the form closes it ([`CloseForm`]). The text box handles
//! Escape and passes it on, so the form binds it in [`FORM_KEY_CONTEXT`],
//! deeper than the page's: Escape closes the form and leaves the page; the
//! next one closes the page.

use std::cell::Cell;
use std::net::IpAddr;
use std::rc::Rc;

use gpui_kit::base::Radio;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, px, rems, transparent_black, App, AppContext as _, Bounds, Context, ElementId,
    Entity, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement, Orientation,
    ParentElement, Pixels, Role, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, TestSupportExt as _, Window,
};

use super::{PageEvent, WorkspacesPage};
use crate::views::pane_heading;
use crate::views::settings::{SelectNextOption, SelectPreviousOption, RADIO_KEY_CONTEXT};
use crate::workspace_vm::{
    edit_title, shown_runtime_line, validate_address, validate_destination, validate_listen,
    validate_name, validate_port, validate_remote_home, ADDRESS_LABEL, ADDRESS_PLACEHOLDER,
    ADVANCED_LABEL, ANOTHER_MACHINE, CANCEL_LABEL, CONNECTION_LABEL, CREATE_LABEL,
    DESTINATION_HELP, DESTINATION_LABEL, DESTINATION_PLACEHOLDER, FORWARD_CHOICE, FORWARD_HELP,
    HOME_HELP, HOME_LABEL, HTTPS_CHOICE, HTTPS_HELP, HTTPS_PORT_LABEL, LISTEN_LABEL, NAME_LABEL,
    NEW_WORKSPACE_LABEL, PORT_INVALID, RUNTIME_LABEL, SAVE_LABEL, SSH_PORT_LABEL, THIS_COMPUTER,
};
use crate::workspaces::{
    DataPathChoice, Place, SshRuntime, WorkspaceId, DEFAULT_HTTPS_LISTEN, DEFAULT_HTTPS_PORT,
    DEFAULT_REMOTE_HOME,
};

gpui_kit::actions!(
    smithagents_app,
    [
        /// Close the start page's open form: the page stays.
        CloseForm,
    ]
);

/// Key context of the form, for its key bindings (Escape closes it, see
/// [`crate::app_root::init`]).
pub const FORM_KEY_CONTEXT: &str = "WorkspaceForm";
/// Element id of the form.
pub const FORM_ID: &str = "workspace-form";
/// Element id of the form's title: `New Workspace`, or `Edit <name>`.
pub const FORM_TITLE_ID: &str = "workspace-form-title";
/// Element id of the name field.
pub const NAME_INPUT_ID: &str = "workspace-name";
/// Element id of the sentence under the name field (a status; absent when
/// the name was not refused). Each field's sentence has its field's id and
/// `-error`.
pub const NAME_ERROR_ID: &str = "workspace-name-error";
/// Element id of the Workspace's runtime: the New form's choice (a radio
/// group, [`WHERE_LOCAL_ID`] and [`WHERE_SSH_ID`]), the Edit form's line.
pub const WHERE_ID: &str = "workspace-where";
/// Element id of the New form's `This computer`.
pub const WHERE_LOCAL_ID: &str = "workspace-where-local";
/// Element id of the New form's `Another machine, over SSH`.
pub const WHERE_SSH_ID: &str = "workspace-where-ssh";
/// Element ids of the SSH destination field, the sentence under it when it
/// is refused, and its text.
pub const DESTINATION_INPUT_ID: &str = "workspace-destination";
pub const DESTINATION_ERROR_ID: &str = "workspace-destination-error";
pub const DESTINATION_HELP_ID: &str = "workspace-destination-help";
/// Element ids of the SSH port field and its refusal.
pub const SSH_PORT_INPUT_ID: &str = "workspace-ssh-port";
pub const SSH_PORT_ERROR_ID: &str = "workspace-ssh-port-error";
/// Element ids of the field of the folder on that machine, its refusal and
/// its text.
pub const HOME_INPUT_ID: &str = "workspace-home";
pub const HOME_ERROR_ID: &str = "workspace-home-error";
pub const HOME_HELP_ID: &str = "workspace-home-help";
/// Element id of the connection's choice (a radio group).
pub const CONNECTION_ID: &str = "workspace-connection";
/// Element ids of the HTTPS choice and its text.
pub const CONNECTION_HTTPS_ID: &str = "workspace-connection-https";
pub const HTTPS_HELP_ID: &str = "workspace-connection-https-help";
/// Element ids of the port-forward choice and its text.
pub const CONNECTION_FORWARD_ID: &str = "workspace-connection-forward";
pub const FORWARD_HELP_ID: &str = "workspace-connection-forward-help";
/// Element ids of the HTTPS port field and its refusal (with HTTPS only).
pub const HTTPS_PORT_INPUT_ID: &str = "workspace-https-port";
pub const HTTPS_PORT_ERROR_ID: &str = "workspace-https-port-error";
/// Element ids of the listen address field and its refusal (with HTTPS only).
pub const LISTEN_INPUT_ID: &str = "workspace-listen";
pub const LISTEN_ERROR_ID: &str = "workspace-listen-error";
/// Element ids of the field of the address this computer connects to and
/// its refusal (with HTTPS only).
pub const ADDRESS_INPUT_ID: &str = "workspace-address";
pub const ADDRESS_ERROR_ID: &str = "workspace-address-error";
/// Element id of the New form's `Create Workspace`.
pub const CREATE_ID: &str = "workspace-create";
/// Element id of the Edit form's `Save`.
pub const SAVE_ID: &str = "workspace-save";
/// Element id of the form's `Cancel`.
pub const CANCEL_FORM_ID: &str = "workspace-form-cancel";
/// Element id of why the last create or save failed, under the buttons (a
/// status; absent when there is nothing to say).
pub const FORM_ERROR_ID: &str = "workspace-form-error";

/// Which form is open.
enum FormKind {
    New,
    /// The Edit form of Workspace `id`; `title` is [`edit_title`] of its name
    /// as shown when the form opened.
    Edit {
        id: WorkspaceId,
        title: String,
    },
}

/// One of the form's text fields, which its events name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldName {
    Name,
    Destination,
    SshPort,
    Home,
    HttpsPort,
    Listen,
    Address,
}

/// Room left below a refused field when it is scrolled into view before
/// its refusal is first drawn: the refusal is one line of small text.
const REFUSAL_ROOM: Pixels = px(24.);

/// Where a part of the form was drawn in the last frame, in the window.
#[derive(Clone, Default)]
struct Drawn(Rc<Cell<Option<Bounds<Pixels>>>>);

/// A part of the form that holds one place the focus can be: the page
/// scrolls it into view when the keyboard moves the focus into it from
/// another element of this window. Not for a mouse focus, which would move
/// a half-hidden choice or button from under the pointer before the click
/// ends (GPUI then drops the click), and not when the window becomes active
/// again, which would undo where the person scrolled the page.
struct Part {
    /// Tracked on the part (never a Tab stop itself): the focus of the
    /// control inside is in it.
    focus: FocusHandle,
    drawn: Drawn,
    _focus_in: Subscription,
}

impl Part {
    fn new(window: &mut Window, cx: &mut Context<WorkspacesPage>) -> Self {
        let focus = cx.focus_handle();
        let drawn = Drawn::default();
        let at = drawn.clone();
        let focus_in = cx.on_focus_in(&focus, window, move |page, window, cx| {
            let shown = std::mem::take(&mut page.reveal_shown_form);
            if shown || (window.last_input_was_keyboard() && page.focus_moved_in_window()) {
                page.reveal(at.0.get(), px(0.), cx)
            }
        });
        Self {
            focus,
            drawn,
            _focus_in: focus_in,
        }
    }

    /// `content`, as this part: where it is drawn is kept, and the focus in
    /// it is seen.
    fn wrap(&self, content: impl IntoElement) -> impl IntoElement {
        let drawn = self.drawn.0.clone();
        div()
            .relative()
            .track_focus(&self.focus)
            .child(content)
            .child(
                canvas(move |bounds, _, _| drawn.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
    }
}

/// A text field and the sentence under it.
struct Field {
    input: Entity<InputState>,
    /// Why what it holds was refused, until it changes.
    error: Option<&'static str>,
    /// The field with its caption, its text and its refusal.
    part: Part,
    _events: Subscription,
}

impl Field {
    /// A field holding `value`, with `placeholder` when it is empty. Enter in
    /// it is the primary button; a change takes its refusal away.
    fn new(
        name: FieldName,
        value: &str,
        placeholder: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<WorkspacesPage>,
    ) -> Self {
        let value = value.to_owned();
        let input = cx.new(|cx| {
            let state = InputState::new(window, cx);
            let state = match placeholder {
                Some(text) => state.placeholder(text),
                None => state,
            };
            state.default_value(value)
        });
        let events = cx.subscribe_in(
            &input,
            window,
            move |page, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => page.submit_form(window, cx),
                InputEvent::Change => page.field_changed(name, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );
        Self {
            input,
            error: None,
            part: Part::new(window, cx),
            _events: events,
        }
    }

    /// What `check` makes of the text; its refusal goes under the field.
    fn checked<T>(
        &mut self,
        check: impl Fn(&str) -> Result<T, &'static str>,
        cx: &App,
    ) -> Option<T> {
        match check(&self.input.read(cx).value()) {
            Ok(value) => {
                self.error = None;
                Some(value)
            }
            Err(text) => {
                self.error = Some(text);
                None
            }
        }
    }

    /// What `check` makes of the text of a field not shown, `fallback`
    /// when it refuses it: nothing goes under the field.
    fn quietly<T>(
        &mut self,
        check: impl Fn(&str) -> Result<T, &'static str>,
        fallback: T,
        cx: &App,
    ) -> T {
        self.error = None;
        check(&self.input.read(cx).value()).unwrap_or(fallback)
    }
}

/// A port from 1 to 65535, which may not be blank.
fn required_port(text: &str) -> Result<u16, &'static str> {
    validate_port(text, false)?.ok_or(PORT_INVALID)
}

/// The open form.
pub(super) struct WorkspaceForm {
    kind: FormKind,
    name: Field,
    /// Where it runs: on another machine. The New form's choice; the Edit
    /// form's Workspace's, which never changes.
    ssh: bool,
    destination: Field,
    ssh_port: Field,
    home: Field,
    /// The connection: HTTPS, else always the port-forward.
    https: bool,
    https_port: Field,
    listen: Field,
    address: Field,
    /// What the HTTPS port and the Advanced fields started with, which they
    /// give while the port-forward is chosen and they hold what is refused.
    started: (u16, IpAddr, Option<String>),
    /// Why the last create or save failed.
    error: Option<String>,
    /// The parts that hold a choice (with its text), and the buttons.
    where_local: Part,
    where_ssh: Part,
    https_choice: Part,
    forward_choice: Part,
    buttons: Part,
    /// Each choice's own focus, in its group's order: this computer, then
    /// another machine; HTTPS, then the port-forward. The arrow keys move
    /// between them.
    where_radios: [FocusHandle; 2],
    connection_radios: [FocusHandle; 2],
}

/// One of the form's two choices, for its arrow keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Where,
    Connection,
}

impl WorkspaceForm {
    /// The New form: an empty name, on this computer, and the SSH fields
    /// with the design's defaults.
    pub(super) fn new(window: &mut Window, cx: &mut Context<WorkspacesPage>) -> Self {
        Self::with_kind(FormKind::New, None, window, cx)
    }

    /// The Edit form of Workspace `id`, whose first runtime is at `runtime`:
    /// its title names it `title_name`, as its row does, its name field is
    /// filled in with `value`, and for another machine the SSH fields with
    /// what `runtime` holds.
    pub(super) fn edit(
        id: WorkspaceId,
        title_name: &str,
        value: &str,
        runtime: &Place,
        window: &mut Window,
        cx: &mut Context<WorkspacesPage>,
    ) -> Self {
        let kind = FormKind::Edit {
            id,
            title: edit_title(title_name),
        };
        let ssh = match runtime {
            Place::ThisComputer => None,
            Place::Ssh(ssh) => Some(ssh),
        };
        let form = Self::with_kind(kind, ssh, window, cx);
        let value = value.to_owned();
        form.name
            .input
            .update(cx, |field, cx| field.set_value(value, window, cx));
        form
    }

    /// On another machine when `ssh` is given: the SSH fields hold what it
    /// holds, else the design's defaults.
    fn with_kind(
        kind: FormKind,
        ssh: Option<&SshRuntime>,
        window: &mut Window,
        cx: &mut Context<WorkspacesPage>,
    ) -> Self {
        let destination = ssh.map_or("", |ssh| ssh.destination.as_str());
        let ssh_port = ssh
            .and_then(|ssh| ssh.port)
            .map(|port| port.to_string())
            .unwrap_or_default();
        let home = ssh.map_or(DEFAULT_REMOTE_HOME, |ssh| ssh.home.as_str());
        let https = ssh.is_none_or(|ssh| ssh.data_path == DataPathChoice::Auto);
        let started = ssh.map_or((DEFAULT_HTTPS_PORT, DEFAULT_HTTPS_LISTEN, None), |ssh| {
            (ssh.https_port, ssh.https_listen, ssh.https_address.clone())
        });
        let address = started.2.clone().unwrap_or_default();
        Self {
            kind,
            name: Field::new(FieldName::Name, "", None, window, cx),
            ssh: ssh.is_some(),
            destination: Field::new(
                FieldName::Destination,
                destination,
                Some(DESTINATION_PLACEHOLDER),
                window,
                cx,
            ),
            ssh_port: Field::new(FieldName::SshPort, &ssh_port, None, window, cx),
            home: Field::new(FieldName::Home, home, None, window, cx),
            https,
            https_port: Field::new(
                FieldName::HttpsPort,
                &started.0.to_string(),
                None,
                window,
                cx,
            ),
            listen: Field::new(FieldName::Listen, &started.1.to_string(), None, window, cx),
            address: Field::new(
                FieldName::Address,
                &address,
                Some(ADDRESS_PLACEHOLDER),
                window,
                cx,
            ),
            started,
            error: None,
            where_local: Part::new(window, cx),
            where_ssh: Part::new(window, cx),
            https_choice: Part::new(window, cx),
            forward_choice: Part::new(window, cx),
            buttons: Part::new(window, cx),
            where_radios: [cx.focus_handle(), cx.focus_handle()],
            connection_radios: [cx.focus_handle(), cx.focus_handle()],
        }
    }

    /// The Workspace the Edit form is for; `None` for the New form.
    pub(super) fn edits(&self) -> Option<&WorkspaceId> {
        match &self.kind {
            FormKind::New => None,
            FormKind::Edit { id, .. } => Some(id),
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<WorkspacesPage>) {
        self.name
            .input
            .update(cx, |name, cx| name.focus(window, cx));
    }

    pub(super) fn set_error(&mut self, text: String) {
        self.error = Some(text);
    }

    fn field_mut(&mut self, name: FieldName) -> &mut Field {
        match name {
            FieldName::Name => &mut self.name,
            FieldName::Destination => &mut self.destination,
            FieldName::SshPort => &mut self.ssh_port,
            FieldName::Home => &mut self.home,
            FieldName::HttpsPort => &mut self.https_port,
            FieldName::Listen => &mut self.listen,
            FieldName::Address => &mut self.address,
        }
    }

    /// The first field, top to bottom, whose refusal shows.
    fn first_refused(&self) -> Option<&Field> {
        [
            &self.name,
            &self.destination,
            &self.ssh_port,
            &self.home,
            &self.https_port,
            &self.listen,
            &self.address,
        ]
        .into_iter()
        .find(|field| field.error.is_some())
    }

    /// The name and the place of the runtime the shown fields make, each
    /// checked; `None` when one is refused, with every refusal under its
    /// field.
    fn read(&mut self, cx: &App) -> Option<(String, Place)> {
        let name = self.name.checked(validate_name, cx);
        if !self.ssh {
            for field in [
                &mut self.destination,
                &mut self.ssh_port,
                &mut self.home,
                &mut self.https_port,
                &mut self.listen,
                &mut self.address,
            ] {
                field.error = None;
            }
            return name.map(|name| (name, Place::ThisComputer));
        }
        let destination = self.destination.checked(validate_destination, cx);
        let port = self.ssh_port.checked(|text| validate_port(text, true), cx);
        let home = self.home.checked(validate_remote_home, cx);
        let (https_port, https_listen, https_address) = if self.https {
            (
                self.https_port.checked(required_port, cx),
                self.listen.checked(validate_listen, cx),
                self.address.checked(validate_address, cx),
            )
        } else {
            let (port, listen, address) = self.started.clone();
            (
                Some(self.https_port.quietly(required_port, port, cx)),
                Some(self.listen.quietly(validate_listen, listen, cx)),
                Some(self.address.quietly(validate_address, address, cx)),
            )
        };
        let data_path = if self.https {
            DataPathChoice::Auto
        } else {
            DataPathChoice::PortForward
        };
        let runtime = SshRuntime {
            destination: destination?,
            port: port?,
            home: home?,
            data_path,
            https_port: https_port?,
            https_listen: https_listen?,
            https_address: https_address?,
        };
        Some((name?, Place::Ssh(runtime)))
    }

    pub(super) fn render(&self, cx: &Context<WorkspacesPage>) -> impl IntoElement {
        let theme = cx.theme();
        let paint = Paint {
            foreground: theme.foreground,
            muted: theme.muted_foreground,
            danger: theme.danger,
            primary: theme.primary,
            primary_foreground: theme.primary_foreground,
            input: theme.input,
            ring: theme.ring,
        };
        let (border, foreground) = (theme.border, theme.foreground);
        let (title, primary_id, primary_label): (SharedString, _, _) = match &self.kind {
            FormKind::New => (NEW_WORKSPACE_LABEL.into(), CREATE_ID, CREATE_LABEL),
            FormKind::Edit { title, .. } => (title.clone().into(), SAVE_ID, SAVE_LABEL),
        };
        let is_new = matches!(self.kind, FormKind::New);
        // A Workspace's runtime is chosen when it is made. The Edit form's
        // line says it with its own word, so it has no caption.
        let where_it_runs = if is_new {
            self.where_choice(&paint, cx).into_any_element()
        } else {
            Label::new(shown_runtime_line(if self.ssh {
                ANOTHER_MACHINE
            } else {
                THIS_COMPUTER
            }))
            .id(WHERE_ID)
            .text_sm()
            .into_any_element()
        };
        v_flex()
            .id(FORM_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(title.clone())
            .key_context(FORM_KEY_CONTEXT)
            .on_action(cx.listener(|page, _: &CloseForm, _, cx| page.close_form(cx)))
            .w_full()
            .gap_3()
            .p_4()
            .rounded_md()
            .border_1()
            .border_color(border)
            .child(pane_heading(FORM_TITLE_ID, title, foreground))
            .child(text_field(
                &self.name,
                (NAME_LABEL, NAME_INPUT_ID, NAME_ERROR_ID),
                None,
                &paint,
            ))
            .child(
                v_flex()
                    .gap_1p5()
                    .when(is_new, |this| {
                        this.child(caption(RUNTIME_LABEL, paint.muted))
                    })
                    .child(where_it_runs),
            )
            .when(self.ssh, |this| this.child(self.ssh_fields(&paint, cx)))
            .child(
                self.buttons.wrap(
                    v_flex()
                        .gap_3()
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
                                        .on_click(
                                            cx.listener(|page, _, _, cx| page.close_form(cx)),
                                        ),
                                )
                                .child(
                                    Button::new(primary_id)
                                        .label(primary_label)
                                        .primary()
                                        .small()
                                        .on_click(cx.listener(|page, _, window, cx| {
                                            page.submit_form(window, cx)
                                        })),
                                ),
                        )
                        .when_some(self.error.clone(), |this, text| {
                            this.child(status(FORM_ERROR_ID, text, paint.danger))
                        }),
                ),
            )
    }

    /// The New form's choice of the Workspace's runtime.
    fn where_choice(&self, paint: &Paint, cx: &Context<WorkspacesPage>) -> impl IntoElement {
        let (here, there) = (cx.entity().downgrade(), cx.entity().downgrade());
        arrow_keys(radio_group(WHERE_ID, RUNTIME_LABEL), Group::Where, cx)
            .gap_1()
            .child(
                self.where_local.wrap(
                    choice(WHERE_LOCAL_ID, THIS_COMPUTER, !self.ssh, (1, 2), paint)
                        .track_focus(&self.where_radios[0])
                        .on_change(move |_, _, _, cx| {
                            let _ = here.update(cx, |page, cx| page.choose_where(false, cx));
                        }),
                ),
            )
            .child(
                self.where_ssh.wrap(
                    choice(WHERE_SSH_ID, ANOTHER_MACHINE, self.ssh, (2, 2), paint)
                        .track_focus(&self.where_radios[1])
                        .on_change(move |_, _, _, cx| {
                            let _ = there.update(cx, |page, cx| page.choose_where(true, cx));
                        }),
                ),
            )
    }

    /// The fields of a Workspace on another machine, in the design's order.
    fn ssh_fields(&self, paint: &Paint, cx: &Context<WorkspacesPage>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(text_field(
                &self.destination,
                (
                    DESTINATION_LABEL,
                    DESTINATION_INPUT_ID,
                    DESTINATION_ERROR_ID,
                ),
                Some((DESTINATION_HELP_ID, DESTINATION_HELP)),
                paint,
            ))
            .child(port_field(
                &self.ssh_port,
                (SSH_PORT_LABEL, SSH_PORT_INPUT_ID, SSH_PORT_ERROR_ID),
                paint,
            ))
            .child(text_field(
                &self.home,
                (HOME_LABEL, HOME_INPUT_ID, HOME_ERROR_ID),
                Some((HOME_HELP_ID, HOME_HELP)),
                paint,
            ))
            .child(
                v_flex()
                    .gap_1p5()
                    .child(caption(CONNECTION_LABEL, paint.muted))
                    .child(self.connection_choice(paint, cx)),
            )
            .when(self.https, |this| {
                this.child(
                    v_flex()
                        .gap_1p5()
                        .child(caption(ADVANCED_LABEL, paint.muted))
                        .child(text_field(
                            &self.listen,
                            (LISTEN_LABEL, LISTEN_INPUT_ID, LISTEN_ERROR_ID),
                            None,
                            paint,
                        ))
                        .child(text_field(
                            &self.address,
                            (ADDRESS_LABEL, ADDRESS_INPUT_ID, ADDRESS_ERROR_ID),
                            None,
                            paint,
                        )),
                )
            })
    }

    /// HTTPS, with its port while it is chosen, or always the port-forward;
    /// each choice with its text under it.
    fn connection_choice(&self, paint: &Paint, cx: &Context<WorkspacesPage>) -> impl IntoElement {
        let (https, forward) = (cx.entity().downgrade(), cx.entity().downgrade());
        arrow_keys(
            radio_group(CONNECTION_ID, CONNECTION_LABEL),
            Group::Connection,
            cx,
        )
        .gap_1p5()
        .child(
            self.https_choice.wrap(
                v_flex()
                    .gap_1()
                    .child(
                        choice(CONNECTION_HTTPS_ID, HTTPS_CHOICE, self.https, (1, 2), paint)
                            .track_focus(&self.connection_radios[0])
                            .on_change(move |_, _, _, cx| {
                                let _ =
                                    https.update(cx, |page, cx| page.choose_connection(true, cx));
                            }),
                    )
                    .child(help(HTTPS_HELP_ID, HTTPS_HELP, paint.muted)),
            ),
        )
        .when(self.https, |this| {
            this.child(div().pl_6().child(port_field(
                &self.https_port,
                (HTTPS_PORT_LABEL, HTTPS_PORT_INPUT_ID, HTTPS_PORT_ERROR_ID),
                paint,
            )))
        })
        .child(
            self.forward_choice.wrap(
                v_flex()
                    .gap_1()
                    .child(
                        choice(
                            CONNECTION_FORWARD_ID,
                            FORWARD_CHOICE,
                            !self.https,
                            (2, 2),
                            paint,
                        )
                        .track_focus(&self.connection_radios[1])
                        .on_change(move |_, _, _, cx| {
                            let _ =
                                forward.update(cx, |page, cx| page.choose_connection(false, cx));
                        }),
                    )
                    .child(help(FORWARD_HELP_ID, FORWARD_HELP, paint.muted)),
            ),
        )
    }
}

impl WorkspacesPage {
    /// Checks every field shown: each refusal shows under its field; else
    /// the page says [`PageEvent::Create`] (the New form) or
    /// [`PageEvent::Edit`] (the Edit form) with the name trimmed and the
    /// runtime the fields make.
    ///
    /// On a refusal the first field refused, top to bottom, takes the focus
    /// and is scrolled into view with room for its refusal below it.
    pub(super) fn submit_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut() else {
            return;
        };
        form.error = None;
        let event = match form.read(cx) {
            Some((name, runtime)) => Some(match &form.kind {
                FormKind::New => {
                    tracing::debug!("create, from the start page");
                    PageEvent::Create { name, runtime }
                }
                FormKind::Edit { id, .. } => {
                    tracing::debug!(workspace = %id, "edit, from the start page");
                    PageEvent::Edit {
                        id: id.clone(),
                        name,
                        runtime,
                    }
                }
            }),
            None => {
                tracing::debug!("a field of the form is refused");
                None
            }
        };
        let refused = form
            .first_refused()
            .map(|field| (field.input.clone(), field.part.drawn.0.get()));
        if let Some((input, drawn)) = refused {
            input.update(cx, |input, cx| input.focus(window, cx));
            self.reveal(drawn, REFUSAL_ROOM, cx);
        }
        if let Some(event) = event {
            cx.emit(event);
        }
        cx.notify();
    }

    /// A field's refusal goes once it changes.
    fn field_changed(&mut self, name: FieldName, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            if form.field_mut(name).error.take().is_some() {
                cx.notify();
            }
        }
    }

    /// The New form's choice: on another machine (`ssh`), or on this
    /// computer.
    fn choose_where(&mut self, ssh: bool, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut().filter(|form| form.edits().is_none()) {
            form.ssh = ssh;
            cx.notify();
        }
    }

    /// The connection: HTTPS (`https`), or always the port-forward.
    fn choose_connection(&mut self, https: bool, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            form.https = https;
            cx.notify();
        }
    }

    /// An arrow key in `group`: the focus moves to its other choice, which
    /// is chosen, as in the Settings pane's radio groups (with two choices,
    /// either way is the other one).
    fn step_choice(&mut self, group: Group, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref() else {
            return;
        };
        let radios = match group {
            Group::Where => &form.where_radios,
            Group::Connection => &form.connection_radios,
        };
        let Some(current) = radios.iter().position(|radio| radio.is_focused(window)) else {
            return;
        };
        let next = 1 - current;
        let to = radios[next].clone();
        tracing::debug!(?group, next, "a choice's arrow key");
        to.focus(window, cx);
        match group {
            Group::Where => self.choose_where(next == 1, cx),
            Group::Connection => self.choose_connection(next == 0, cx),
        }
    }
}

/// `group`'s element, taking the Settings pane's arrow keys for a radio
/// group.
fn arrow_keys<E: InteractiveElement>(element: E, group: Group, cx: &Context<WorkspacesPage>) -> E {
    element
        .key_context(RADIO_KEY_CONTEXT)
        .on_action(
            cx.listener(move |page, _: &SelectPreviousOption, window, cx| {
                page.step_choice(group, window, cx)
            }),
        )
        .on_action(cx.listener(move |page, _: &SelectNextOption, window, cx| {
            page.step_choice(group, window, cx)
        }))
}

/// The colours the form's lines and choices are drawn in.
struct Paint {
    foreground: Hsla,
    muted: Hsla,
    danger: Hsla,
    /// A chosen choice's ring and fill, and its dot.
    primary: Hsla,
    primary_foreground: Hsla,
    /// A choice's ring while it is not chosen.
    input: Hsla,
    /// The keyboard focus ring.
    ring: Hsla,
}

/// A radio group, `label` its accessible name, whose choices run top to
/// bottom, as the kit's own group says.
fn radio_group(
    id: &'static str,
    label: &'static str,
) -> impl IntoElement + ParentElement + Styled + InteractiveElement {
    v_flex()
        .id(id)
        .role(Role::RadioGroup)
        .test_support()
        .aria_label(label)
        .aria_orientation(Orientation::Vertical)
}

/// One choice of a radio group, its place `(position, of)` in the group:
/// the ring (filled when `checked`) and `label`, which is also its name.
fn choice(
    id: &'static str,
    label: &'static str,
    checked: bool,
    (position, of): (usize, usize),
    paint: &Paint,
) -> Radio {
    let ring = paint.ring;
    Radio::new(id)
        .checked(checked)
        .accessibility_label(label)
        .set_position(position, of)
        .flex()
        .items_center()
        .gap_2()
        .px_1()
        .py_0p5()
        .rounded_md()
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |style| style.border_color(ring))
        .child(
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
                }),
        )
        .child(Label::new(label).text_sm().text_color(paint.foreground))
}

/// `field` under its caption, `(caption, its input's id, its refusal's id)`,
/// with `help` (its id and text) under it when given, then its refusal.
fn text_field(
    field: &Field,
    ids: (&'static str, &'static str, &'static str),
    help_text: Option<(&'static str, &'static str)>,
    paint: &Paint,
) -> impl IntoElement {
    field_of(field, ids, help_text, None, paint)
}

/// [`text_field`] for a port: a narrow input.
fn port_field(
    field: &Field,
    ids: (&'static str, &'static str, &'static str),
    paint: &Paint,
) -> impl IntoElement {
    field_of(field, ids, None, Some(px(160.)), paint)
}

/// [`text_field`], its input `width` wide when given, else as wide as the
/// form; the whole of it is the field's [`Part`].
fn field_of(
    field: &Field,
    (label, input_id, error_id): (&'static str, &'static str, &'static str),
    help_text: Option<(&'static str, &'static str)>,
    width: Option<Pixels>,
    paint: &Paint,
) -> impl IntoElement {
    let input = Input::new(&field.input)
        .id(input_id)
        .aria_label(label)
        .small();
    field.part.wrap(
        v_flex()
            .gap_1p5()
            .child(caption(label, paint.muted))
            .child(match width {
                Some(width) => div().w(width).child(input),
                None => div().w_full().child(input),
            })
            .when_some(help_text, |this, (id, text)| {
                this.child(help(id, text, paint.muted))
            })
            // The input has no way to point at its error, so the line is a
            // status that announces itself.
            .when_some(field.error, |this, text| {
                this.child(status(error_id, text, paint.danger))
            }),
    )
}

/// The small muted text over a field.
fn caption(text: &'static str, color: Hsla) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(text)
}

/// The text under a field or a choice.
fn help(id: &'static str, text: &'static str, color: Hsla) -> impl IntoElement {
    Label::new(text).id(id).text_xs().text_color(color)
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

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::{
        accesskit, canvas, Context, Element as _, IntoElement, Orientation, Render,
        RenderOnce as _, Role, TestAppContext, Window,
    };

    use super::*;

    fn paint() -> Paint {
        Paint {
            foreground: Hsla::default(),
            muted: Hsla::default(),
            danger: Hsla::default(),
            primary: Hsla::default(),
            primary_foreground: Hsla::default(),
            input: Hsla::default(),
            ring: Hsla::default(),
        }
    }

    #[test]
    fn a_choice_is_a_vertical_radio_group() {
        let mut node = accesskit::Node::new(Role::RadioGroup);
        radio_group(CONNECTION_ID, CONNECTION_LABEL)
            .into_element()
            .write_a11y_info(&mut node);
        assert_eq!(node.orientation(), Some(Orientation::Vertical));
        assert_eq!(node.label(), Some(CONNECTION_LABEL));
    }

    /// Draws `choice` (its place `position` of 2) in a canvas and keeps what
    /// it tells assistive technology.
    struct Probe {
        position: usize,
        node: Rc<RefCell<Option<accesskit::Node>>>,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (position, kept) = (self.position, self.node.clone());
            canvas(
                move |_, window, cx| {
                    let mut node = accesskit::Node::new(Role::RadioButton);
                    choice(WHERE_SSH_ID, ANOTHER_MACHINE, true, (position, 2), &paint())
                        .render(window, cx)
                        .into_element()
                        .write_a11y_info(&mut node);
                    *kept.borrow_mut() = Some(node);
                },
                |_, _, _, _| {},
            )
        }
    }

    #[gpui_kit::test]
    fn each_choice_says_its_place_in_its_group(cx: &mut TestAppContext) {
        for position in [1, 2] {
            let node = Rc::new(RefCell::new(None));
            let kept = node.clone();
            let (_, cx) = cx.add_window_view(move |_, _| Probe {
                position,
                node: kept,
            });
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let node = node.borrow_mut().take().expect("the choice was drawn");
            assert_eq!(node.position_in_set(), Some(position));
            assert_eq!(node.size_of_set(), Some(2));
            assert_eq!(node.label(), Some(ANOTHER_MACHINE));
        }
    }
}
