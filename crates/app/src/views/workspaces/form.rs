//! The start page's four forms, one open at a time
//! ([`WorkspacesPage::open_form`], [`WorkspacesPage::open_rename`],
//! [`WorkspacesPage::open_edit_runtime`], [`WorkspacesPage::open_add_runtime`]),
//! drawn in place of the page's `New Workspace` button:
//!
//! - The New form: a Workspace's name, then its first runtime's fields as
//!   one group, captioned `First runtime` with `You can add more runtimes
//!   later.` under it: its `Runtime name` (blank, the default it would have
//!   in grey), its `Runtime` (a choice: `This computer`, selected, or
//!   `Another machine, over SSH`) and the SSH fields for the second; then
//!   `Create Workspace` and `Cancel`. With the SSH fields, `Check the machine`
//!   stands between them: it checks the runtime's fields as Create does,
//!   then asks the root to check that machine, whose list shows under the
//!   SSH fields until a field changes. It saves and makes nothing. While an
//!   operation runs it is disabled, under [`ONE_OPERATION_TEXT`]. So is
//!   `Create Workspace` then, with the SSH fields only: the root follows
//!   that create with Install's question, which an operation under way
//!   would not let run. With `This computer` chosen it stays enabled.
//! - The Add form of a Workspace's runtime: `Add a runtime to <name>`, the
//!   same group of runtime fields with no caption (the form, named by its
//!   title, is its group), `Add runtime` and `Cancel`, and `Check the
//!   machine` between them as in the New form, which it disables, and
//!   `Add runtime` with it, while an operation runs and another machine is
//!   chosen. `This computer` is chosen when the Workspace has no runtime
//!   there; when it has one, that choice is drawn disabled, no Tab stop,
//!   with the sentence that says why under it. The runtime's name is checked
//!   against the shown names of the Workspace's runtimes. What the list
//!   refuses of its place shows under its field
//!   ([`WorkspacesPage::form_refused`]).
//! - The Rename form of a Workspace: `Rename <name>`, its name filled in,
//!   and `Save` and `Cancel`.
//! - The Edit form of a runtime: `Edit <its shown name>`, its `Runtime name`
//!   filled in (blank when it has none, the default it would have in grey),
//!   its kind as a line, `Runtime: <choice>` (a runtime never moves to
//!   another kind), the SSH fields filled in for one on another machine, and
//!   `Save` and `Cancel`. For the runtime the shell shows only the name
//!   changes: the SSH fields and the Connection choice are drawn disabled
//!   under the line [`SHOW_ANOTHER_FIRST`] ([`SSH_FIELDS_REASON_ID`]), are no Tab stops and
//!   are not checked, and the form sends the place the runtime has.
//!
//! In the New and Edit forms the runtime name's placeholder is the default
//! the runtime would have with what the form holds: `This computer`, or the
//! SSH destination as typed and trimmed, none while that is blank. It is
//! only a hint: a blank runtime name is no name.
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
//! ([`validate_name`] for a Workspace's name, the same check for both forms;
//! [`validate_runtime_name`] for a runtime's, then, in the Edit form, that
//! no other runtime of its Workspace is shown by the name it would have
//! ([`runtime_name_refused`], which lets a name it already shared stand);
//! and the checks of [`crate::workspace_vm`] for the SSH fields, each the
//! client's own rule): each refusal shows under its field, and nothing is
//! sent while one shows; else the page says [`PageEvent::Create`],
//! [`PageEvent::Rename`] or [`PageEvent::EditRuntime`] and the root acts. A
//! refusal goes once its field changes. Why the root's create or save
//! failed shows under the buttons ([`WorkspacesPage::form_failed`]). A
//! field that is not shown is not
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
//! just shown is scrolled to its first field once, however it was opened
//! (Rename or Edit chosen with the pointer from a card far down opens it
//! out of view).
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
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, px, rems, transparent_black, App, AppContext as _, Bounds, Context, ElementId,
    Entity, FocusHandle, Focusable as _, FontWeight, Hsla, InteractiveElement, IntoElement,
    Orientation, ParentElement, Pixels, Role, SharedString, StatefulInteractiveElement as _,
    Styled, Subscription, TestSupportExt as _, Window,
};
use smithagents_core::agent::Isolation;

use super::check::check_list;
use super::{PageEvent, WorkspacesPage};
use crate::check_vm::{
    check_button_label, CheckState, CheckTarget, CHECK_LABEL, ONE_OPERATION_TEXT,
};
use crate::isolation_vm::{CONTAINER_LABEL, WORKTREE_LABEL};
use crate::views::pane_heading;
use crate::views::settings::{SelectNextOption, SelectPreviousOption, RADIO_KEY_CONTEXT};
use crate::workspace_vm::{
    add_runtime_title, edit_title, rename_title, runtime_name_refused, shown_name, shown_name_at,
    shown_runtime_line, validate_address, validate_destination, validate_listen, validate_name,
    validate_port, validate_remote_home, validate_runtime_name, FormField, RuntimeRowVm,
    WorkspaceRowVm, ADDRESS_LABEL, ADDRESS_PLACEHOLDER, ADD_RUNTIME_BUTTON, ADVANCED_LABEL,
    AGENT_ISOLATION_LABEL, ANOTHER_MACHINE, CANCEL_LABEL, CONNECTION_LABEL, CREATE_LABEL,
    DESTINATION_HELP, DESTINATION_LABEL, DESTINATION_PLACEHOLDER, FIRST_RUNTIME_CAPTION,
    FORWARD_CHOICE, FORWARD_HELP, HOME_HELP, HOME_LABEL, HTTPS_CHOICE, HTTPS_HELP,
    HTTPS_PORT_LABEL, LISTEN_LABEL, MORE_RUNTIMES_LATER_TEXT, NAME_LABEL, NEW_WORKSPACE_LABEL,
    PORT_INVALID, RUNTIME_LABEL, RUNTIME_NAME_LABEL, SAVE_LABEL, SAVING_LABEL, SHOW_ANOTHER_FIRST,
    SSH_PORT_LABEL, THIS_COMPUTER, THIS_COMPUTER_TAKEN_TEXT,
};
use crate::workspaces::{
    DataPathChoice, Place, Runtime, RuntimeId, SshRuntime, WorkspaceId, DEFAULT_HTTPS_LISTEN,
    DEFAULT_HTTPS_PORT, DEFAULT_REMOTE_HOME,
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
/// Element id of the form's title: `New Workspace`, `Rename <name>` or
/// `Edit <name>`.
pub const FORM_TITLE_ID: &str = "workspace-form-title";
/// Element id of the Workspace's name field.
pub const NAME_INPUT_ID: &str = "workspace-name";
/// Element id of the sentence under the name field (a status; absent when
/// the name was not refused). Each field's sentence has its field's id and
/// `-error`.
pub const NAME_ERROR_ID: &str = "workspace-name-error";
/// Element ids of the Edit form's runtime name field and its refusal.
pub const RUNTIME_NAME_INPUT_ID: &str = "workspace-runtime-name";
pub const RUNTIME_NAME_ERROR_ID: &str = "workspace-runtime-name-error";
/// Element id of the runtime's kind: the New form's choice (a radio group,
/// [`WHERE_LOCAL_ID`] and [`WHERE_SSH_ID`]), the Edit form's line.
pub const WHERE_ID: &str = "workspace-where";
/// Element id of the New form's `This computer`.
pub const WHERE_LOCAL_ID: &str = "workspace-where-local";
/// Element id of the New form's `Another machine, over SSH`.
pub const WHERE_SSH_ID: &str = "workspace-where-ssh";
/// Element id of the New and Add forms' radio group Agent isolation
/// ([`AGENT_ISOLATION_LABEL`]); its choices are [`form_isolation_id`]s.
pub const FORM_ISOLATION_ID: &str = "form-isolation";
/// Element ids of the radio group's two choices, as [`form_isolation_id`]
/// gives them.
pub const FORM_ISOLATION_WORKTREE_ID: &str = "form-isolation-worktree";
pub const FORM_ISOLATION_CONTAINER_ID: &str = "form-isolation-container";
/// Element id of `isolation`'s choice in the radio group
/// [`FORM_ISOLATION_ID`]: `form-isolation-worktree` or
/// `form-isolation-container`. The group has no other choice: a folder is
/// never chosen here, so its id is the one no element has.
pub fn form_isolation_id(isolation: Isolation) -> ElementId {
    ElementId::Name(
        match isolation {
            Isolation::Worktree => FORM_ISOLATION_WORKTREE_ID,
            Isolation::Container => FORM_ISOLATION_CONTAINER_ID,
            Isolation::Folder => "form-isolation-folder",
        }
        .into(),
    )
}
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
/// Element id of the Rename and Edit forms' `Save`.
pub const SAVE_ID: &str = "workspace-save";
/// Element id of the form's `Cancel`.
pub const CANCEL_FORM_ID: &str = "workspace-form-cancel";
/// Element id of why the last create or save failed, under the buttons (a
/// status; absent when there is nothing to say).
pub const FORM_ERROR_ID: &str = "workspace-form-error";
/// Element id of the line over the SSH fields of the runtime the shell
/// shows, which says why they are disabled (absent on any other form).
pub const SSH_FIELDS_REASON_ID: &str = "workspace-ssh-fields-reason";
/// Element id of the group of the SSH fields, with that line: on the open
/// Workspace's runtime its description says why they are disabled.
pub const SSH_FIELDS_ID: &str = "workspace-ssh-fields";
/// Element id of the New form's `Check the machine`.
pub const CHECK_BUTTON_ID: &str = "workspace-form-check";
/// Element id of the line under the New form's buttons that says why
/// `Check the machine` is disabled while an operation runs (absent else).
pub const FORM_BUSY_ID: &str = "workspace-form-busy";
/// Element id of the runtime's group of fields, in the New and the Add forms:
/// in the New form a group named and captioned `First runtime`, in the Add
/// form (which is its group) with no role of its own.
pub const RUNTIME_GROUP_ID: &str = "workspace-runtime-group";
/// Element id of the line under the New form's caption.
pub const RUNTIME_GROUP_NOTE_ID: &str = "workspace-runtime-group-note";
/// Element id of the line under the Add form's disabled `This computer`: why
/// it is disabled.
pub const WHERE_LOCAL_REASON_ID: &str = "workspace-where-local-reason";
/// Element id of the Add form's `Add runtime`.
pub const ADD_RUNTIME_ID: &str = "workspace-add-runtime";

/// Which form is open.
enum FormKind {
    New,
    /// The Rename form of Workspace `id`; `title` is [`rename_title`] of its
    /// name as its card showed it when the form opened.
    Rename {
        id: WorkspaceId,
        title: String,
    },
    /// The Edit form of the runtime `runtime` of Workspace `workspace`;
    /// `title` is [`edit_title`] of its shown name when the form opened, and
    /// `others` the other runtimes' shown names, as last listed. `was` is
    /// the name it was shown by as the form opened. `kept` is the place the
    /// runtime had when the form opened on the runtime the shell shows,
    /// which is reached as it is while it is shown: the SSH fields are drawn
    /// disabled, and the form sends that place.
    EditRuntime {
        workspace: WorkspaceId,
        runtime: RuntimeId,
        title: String,
        others: Vec<String>,
        was: String,
        kept: Option<Place>,
    },
    /// The Add form of a runtime of Workspace `workspace`; `title` is
    /// [`add_runtime_title`] of its name as its card showed it when the form
    /// opened, `others` the shown names of the runtimes it has, as last
    /// listed, which the runtime's name is checked against. `has_local`: a
    /// usable runtime of it is this computer, so that choice is disabled.
    AddRuntime {
        workspace: WorkspaceId,
        title: String,
        others: Vec<String>,
        has_local: bool,
    },
}

/// One of the form's text fields, which its events name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldName {
    Name,
    RuntimeName,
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

/// How a disabled choice is dimmed, as the kit's input dims a disabled
/// field.
const DISABLED_OPACITY: f32 = 0.5;

/// Where a part of the form was drawn in the last frame, in the window.
#[derive(Clone, Default)]
struct Drawn(Rc<Cell<Option<Bounds<Pixels>>>>);

/// A part of the form that holds one place the focus can be: the page
/// scrolls it into view when the keyboard moves the focus into it from
/// another element of this window. Not for a mouse focus, which would move
/// a half-hidden choice or button from under the pointer before the click
/// ends (GPUI then drops the click), and not when the window becomes active
/// again, which would undo where the person scrolled the page. The page's
/// panel is one too.
pub(super) struct Part {
    /// Tracked on the part (never a Tab stop itself): the focus of the
    /// control inside is in it.
    focus: FocusHandle,
    drawn: Drawn,
    _focus_in: Subscription,
}

impl Part {
    pub(super) fn new(window: &mut Window, cx: &mut Context<WorkspacesPage>) -> Self {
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
    pub(super) fn wrap(&self, content: impl IntoElement) -> impl IntoElement {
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
    error: Option<SharedString>,
    /// The field with its caption, its text and its refusal.
    part: Part,
    /// Drawn disabled ([`Field::disable`]).
    disabled: bool,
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
                InputEvent::Change => page.field_changed(name, window, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );
        Self {
            input,
            error: None,
            part: Part::new(window, cx),
            disabled: false,
            _events: events,
        }
    }

    /// Drawn disabled from now on: it shows what it holds, takes neither
    /// typing nor a click, and is no Tab stop. The kit's input stays one
    /// when disabled, so its focus handle is made none: a handle's clone
    /// shares whether it is a Tab stop.
    fn disable(&mut self, cx: &App) {
        self.disabled = true;
        let _ = self.input.read(cx).focus_handle(cx).tab_stop(false);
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
                self.error = Some(text.into());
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
    /// A Workspace's name: the New and Rename forms'.
    name: Field,
    /// A runtime's own name, which may be blank: the New and Edit forms'.
    runtime_name: Field,
    /// The runtime is on another machine. The New form's choice; the Edit
    /// form's runtime's, which never changes.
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
    /// The form's change was said to the root and not answered yet: the
    /// buttons are disabled, Enter does nothing and the form cannot be
    /// closed, so the answer (which closes the form or marks it) is for the
    /// form that asked.
    saving: bool,
    /// Why the root refused this computer as the runtime's place, under its
    /// choice, until the choice changes: the Add form's.
    local_refusal: Option<SharedString>,
    /// The New form asked the root to check the machine its fields make,
    /// and none of them has changed since: only then is what the root says
    /// of it shown.
    check_asked: bool,
    /// What the check of the machine says, as the root last said it.
    check: Option<CheckState>,
    /// The parts that hold a choice (with its text), and the buttons.
    where_local: Part,
    where_ssh: Part,
    isolation_worktree: Part,
    isolation_container: Part,
    https_choice: Part,
    forward_choice: Part,
    buttons: Part,
    /// Each choice's own focus, in its group's order: this computer, then
    /// another machine; Worktree, then Container; HTTPS, then the
    /// port-forward. The arrow keys move between them.
    where_radios: [FocusHandle; 2],
    isolation_radios: [FocusHandle; 2],
    connection_radios: [FocusHandle; 2],
    /// How the runtime's agents are kept apart: the New form's and the Add
    /// form's choice, Worktree first. Only Container is kept with the
    /// runtime.
    isolation: Isolation,
}

/// One of the form's three choices, for its arrow keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Where,
    Isolation,
    Connection,
}

impl WorkspaceForm {
    /// The New form: an empty name, an empty runtime name (its placeholder
    /// `This computer`), on this computer, and the SSH fields with the
    /// design's defaults.
    pub(super) fn new(window: &mut Window, cx: &mut Context<WorkspacesPage>) -> Self {
        let form = Self::with_kind(FormKind::New, None, window, cx);
        form.show_runtime_default(window, cx);
        form
    }

    /// The Add form of a runtime of the Workspace of `row`: its title names
    /// the Workspace as the card does, the runtime's fields are the New
    /// form's group (a runtime name, the choice of where, the SSH fields).
    /// `This computer` is chosen when the Workspace has none, else that
    /// choice is disabled and another machine chosen. The name is checked
    /// against the shown names of the runtimes `row` lists.
    pub(super) fn add_runtime(
        row: &WorkspaceRowVm,
        window: &mut Window,
        cx: &mut Context<WorkspacesPage>,
    ) -> Self {
        let kind = FormKind::AddRuntime {
            workspace: row.id.clone(),
            title: add_runtime_title(&row.name),
            others: row.runtimes.iter().map(|it| it.shown.clone()).collect(),
            has_local: row.has_this_computer,
        };
        let mut form = Self::with_kind(kind, None, window, cx);
        form.ssh = row.has_this_computer;
        form.set_local_taken(row.has_this_computer);
        form.show_runtime_default(window, cx);
        form
    }

    /// The Rename form of Workspace `id`: its title names it `title_name`,
    /// as its card does, and its name field is filled in with `value`.
    pub(super) fn rename(
        id: WorkspaceId,
        title_name: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<WorkspacesPage>,
    ) -> Self {
        let kind = FormKind::Rename {
            id,
            title: rename_title(title_name),
        };
        let form = Self::with_kind(kind, None, window, cx);
        let value = value.to_owned();
        form.name
            .input
            .update(cx, |field, cx| field.set_value(value, window, cx));
        form
    }

    /// The Edit form of `runtime`, of Workspace `workspace`, as its row
    /// `row` shows it: its title names it by its shown name, its runtime
    /// name field is filled in with its own name as shown (empty when it has
    /// none), and for another machine the SSH fields with what it holds. Its
    /// name is checked against the others `row` lists, unless it stays the
    /// name the runtime was shown by. For the runtime the shell shows
    /// (`open`) only the name can change: the SSH fields and the Connection
    /// choice are drawn disabled, under [`SHOW_ANOTHER_FIRST`], and the form
    /// sends the place the runtime has now.
    pub(super) fn edit_runtime(
        workspace: WorkspaceId,
        row: &RuntimeRowVm,
        runtime: &Runtime,
        open: bool,
        window: &mut Window,
        cx: &mut Context<WorkspacesPage>,
    ) -> Self {
        let kind = FormKind::EditRuntime {
            workspace,
            runtime: runtime.id.clone(),
            title: edit_title(&row.shown),
            others: row.others.clone(),
            was: row.shown.clone(),
            kept: open.then(|| runtime.place.clone()),
        };
        let ssh = match &runtime.place {
            Place::ThisComputer => None,
            Place::Ssh(ssh) => Some(ssh),
        };
        let mut form = Self::with_kind(kind, ssh, window, cx);
        if open {
            for field in [
                &mut form.destination,
                &mut form.ssh_port,
                &mut form.home,
                &mut form.https_port,
                &mut form.listen,
                &mut form.address,
            ] {
                field.disable(cx);
            }
        }
        let value = runtime.name.as_deref().map(shown_name).unwrap_or_default();
        form.runtime_name
            .input
            .update(cx, |field, cx| field.set_value(value, window, cx));
        form.show_runtime_default(window, cx);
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
            runtime_name: Field::new(FieldName::RuntimeName, "", None, window, cx),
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
            saving: false,
            local_refusal: None,
            check_asked: false,
            check: None,
            where_local: Part::new(window, cx),
            where_ssh: Part::new(window, cx),
            isolation_worktree: Part::new(window, cx),
            isolation_container: Part::new(window, cx),
            https_choice: Part::new(window, cx),
            forward_choice: Part::new(window, cx),
            buttons: Part::new(window, cx),
            where_radios: [cx.focus_handle(), cx.focus_handle()],
            isolation_radios: [cx.focus_handle(), cx.focus_handle()],
            connection_radios: [cx.focus_handle(), cx.focus_handle()],
            isolation: Isolation::Worktree,
        }
    }

    /// What the form's Agent isolation keeps with the new runtime: only a
    /// Container choice.
    fn isolation_kept(&self) -> Option<Isolation> {
        (self.isolation == Isolation::Container).then_some(Isolation::Container)
    }

    /// Whether it is the New form.
    pub(super) fn is_new(&self) -> bool {
        matches!(self.kind, FormKind::New)
    }

    /// Whether it has the runtime's group of fields, with `Check the
    /// machine`: the New form and the Add form.
    pub(super) fn has_runtime_group(&self) -> bool {
        matches!(self.kind, FormKind::New | FormKind::AddRuntime { .. })
    }

    /// The Workspace the Add form is for; `None` for another form.
    pub(super) fn adds_to(&self) -> Option<&WorkspaceId> {
        match &self.kind {
            FormKind::AddRuntime { workspace, .. } => Some(workspace),
            _ => None,
        }
    }

    /// The Add form's `This computer` is taken: the Workspace has a runtime
    /// there already. Its choice is then no Tab stop.
    fn local_taken(&self) -> bool {
        matches!(
            self.kind,
            FormKind::AddRuntime {
                has_local: true,
                ..
            }
        )
    }

    /// Records whether the Add form's `This computer` is taken. The choice
    /// is drawn disabled while it is, which also takes it out of the Tab
    /// order. A form that holds no choice of it is not changed.
    fn set_local_taken(&mut self, taken: bool) {
        if let FormKind::AddRuntime { has_local, .. } = &mut self.kind {
            *has_local = taken;
        }
    }

    /// Shows `text` under `field` until it changes: a refusal of the root.
    /// Under the form's buttons for [`FormField::Buttons`].
    pub(super) fn refuse(&mut self, field: FormField, text: String) {
        self.saving = false;
        match field {
            FormField::RuntimeName => self.runtime_name.error = Some(text.into()),
            FormField::Where => self.local_refusal = Some(text.into()),
            FormField::Destination => self.destination.error = Some(text.into()),
            FormField::Home => self.home.error = Some(text.into()),
            FormField::Buttons => self.error = Some(text),
        }
    }

    /// The Workspace the Rename form is for; `None` for another form.
    pub(super) fn renames(&self) -> Option<&WorkspaceId> {
        match &self.kind {
            FormKind::Rename { id, .. } => Some(id),
            _ => None,
        }
    }

    /// The Workspace and the runtime the Edit form is for; `None` for
    /// another form.
    pub(super) fn edits_runtime(&self) -> Option<(&WorkspaceId, &RuntimeId)> {
        match &self.kind {
            FormKind::EditRuntime {
                workspace, runtime, ..
            } => Some((workspace, runtime)),
            _ => None,
        }
    }

    /// Whether the runtime is reached as it is, whatever its fields hold:
    /// the Edit form of the runtime the shell shows.
    fn keeps_place(&self) -> bool {
        matches!(self.kind, FormKind::EditRuntime { kept: Some(_), .. })
    }

    /// Follows the cards given anew: whether what the form changes is still
    /// listed. The Rename form's Workspace is found by its id; the Edit
    /// form's runtime by its id, as the runtime its Workspace uses, and it
    /// takes the other runtimes' shown names as they are now. The New form
    /// always stays.
    pub(super) fn follow(&mut self, rows: &[WorkspaceRowVm]) -> bool {
        match &mut self.kind {
            FormKind::New => true,
            FormKind::AddRuntime {
                workspace, others, ..
            } => {
                let Some(row) = rows.iter().find(|row| &row.id == workspace) else {
                    return false;
                };
                *others = row.runtimes.iter().map(|it| it.shown.clone()).collect();
                let taken = row.has_this_computer;
                // The choice of this computer follows the list as it is now.
                if taken != self.local_taken() {
                    self.set_local_taken(taken);
                    if taken {
                        self.ssh = true;
                    }
                }
                true
            }
            FormKind::Rename { id, .. } => rows.iter().any(|row| &row.id == id),
            FormKind::EditRuntime {
                workspace,
                runtime,
                others,
                ..
            } => {
                let listed = rows
                    .iter()
                    .filter(|row| &row.id == workspace)
                    .flat_map(|row| &row.runtimes)
                    .find(|row| row.runtime.as_ref().is_some_and(|it| &it.id == runtime));
                match listed {
                    Some(row) => {
                        others.clone_from(&row.others);
                        true
                    }
                    None => false,
                }
            }
        }
    }

    /// The form's first field takes the focus: the runtime name in the Edit
    /// form, else the Workspace's name.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<WorkspacesPage>) {
        let first = match self.kind {
            FormKind::EditRuntime { .. } | FormKind::AddRuntime { .. } => &self.runtime_name,
            FormKind::New | FormKind::Rename { .. } => &self.name,
        };
        first.input.update(cx, |name, cx| name.focus(window, cx));
    }

    pub(super) fn set_error(&mut self, text: String) {
        self.saving = false;
        self.error = Some(text);
    }

    /// Whether the form's change waits for the root's answer.
    pub(super) fn is_saving(&self) -> bool {
        self.saving
    }

    /// Shows `state` when this form asked for the check and nothing changed
    /// since; whether it did.
    pub(super) fn show_check(&mut self, state: CheckState) -> bool {
        if self.check_asked {
            self.check = Some(state);
        }
        self.check_asked
    }

    /// A field changed: the list goes, and what the check under way says
    /// is not shown; whether there was one.
    fn clear_check(&mut self) -> bool {
        let had = self.check_asked || self.check.is_some();
        self.check_asked = false;
        self.check = None;
        had
    }

    /// What `Check the machine` checks, its fields checked as Create's
    /// (the runtime's name and the SSH fields: the Workspace's name is not
    /// the machine's): the runtime's shown name and its values. `None` when
    /// one is refused, with every refusal under its field, or without the
    /// SSH fields.
    fn check_target(&mut self, cx: &App) -> Option<CheckTarget> {
        let runtime_name = self.runtime_name.checked(validate_runtime_name, cx);
        let place = self.place(cx);
        let (name, Place::Ssh(runtime)) = (runtime_name?, place?) else {
            return None;
        };
        let name = shown_name_at(name, &Place::Ssh(runtime.clone()));
        Some(CheckTarget::New { name, runtime })
    }

    /// The name of `Check the machine`: [`check_button_label`] of the
    /// runtime's name as typed, else of the destination; [`CHECK_LABEL`]
    /// alone while both are blank.
    fn check_button_name(&self, cx: &App) -> String {
        let typed = shown_name(&self.runtime_name.input.read(cx).value());
        let name = if typed.is_empty() {
            self.destination.input.read(cx).value().trim().to_owned()
        } else {
            typed
        };
        if name.is_empty() {
            CHECK_LABEL.to_owned()
        } else {
            check_button_label(&name)
        }
    }

    /// The first field of the runtime's group, top to bottom, whose refusal
    /// shows: what `Check the machine` checks, never the Workspace's name.
    fn first_refused_of_runtime(&self) -> Option<&Field> {
        [
            &self.runtime_name,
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

    /// The runtime name's placeholder: the default the runtime would have
    /// with what the form holds now, "This computer", or the SSH
    /// destination as typed and trimmed (none while it is blank).
    fn show_runtime_default(&self, window: &mut Window, cx: &mut Context<WorkspacesPage>) {
        let default: SharedString = if self.ssh {
            self.destination
                .input
                .read(cx)
                .value()
                .trim()
                .to_owned()
                .into()
        } else {
            THIS_COMPUTER.into()
        };
        self.runtime_name
            .input
            .update(cx, |field, cx| field.set_placeholder(default, window, cx));
    }

    fn field_mut(&mut self, name: FieldName) -> &mut Field {
        match name {
            FieldName::Name => &mut self.name,
            FieldName::RuntimeName => &mut self.runtime_name,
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
            &self.runtime_name,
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

    /// What the shown fields make, each checked, as the event the page
    /// says: a Workspace's name and its runtime's name and place (the New
    /// form), its new name (Rename), or a runtime's name and place (Edit,
    /// whose name is also checked against the other runtimes' shown names).
    /// `None` when one is refused, with every refusal under its field.
    fn read(&mut self, cx: &App) -> Option<PageEvent> {
        match &self.kind {
            FormKind::New => {
                let name = self.name.checked(validate_name, cx);
                let runtime_name = self.runtime_name.checked(validate_runtime_name, cx);
                let place = self.place(cx);
                Some(PageEvent::Create {
                    name: name?,
                    runtime_name: runtime_name?,
                    place: place?,
                    isolation: self.isolation_kept(),
                })
            }
            FormKind::AddRuntime {
                workspace, others, ..
            } => {
                let (workspace, others) = (workspace.clone(), others.clone());
                let name = self.runtime_name.checked(validate_runtime_name, cx);
                let place = self.place(cx);
                let (name, place) = (name?, place?);
                // Its shown name is not another runtime's: a name is
                // refused, however the runtime came to be shown by it.
                let shown = shown_name_at(name.clone(), &place);
                if let Some(taken) = runtime_name_refused(&others, None, &shown) {
                    self.runtime_name.error = Some(taken.into());
                    return None;
                }
                Some(PageEvent::AddRuntime {
                    workspace,
                    name,
                    place,
                    isolation: self.isolation_kept(),
                })
            }
            FormKind::Rename { id, .. } => {
                let id = id.clone();
                let name = self.name.checked(validate_name, cx)?;
                Some(PageEvent::Rename { id, name })
            }
            FormKind::EditRuntime {
                workspace,
                runtime,
                others,
                was,
                kept,
                ..
            } => {
                let (workspace, runtime, others, was, kept) = (
                    workspace.clone(),
                    runtime.clone(),
                    others.clone(),
                    was.clone(),
                    kept.clone(),
                );
                let name = self.runtime_name.checked(validate_runtime_name, cx);
                // For the runtime the shell shows, the place it has: its
                // fields are disabled and never checked.
                let place = match kept {
                    Some(place) => Some(place),
                    None => self.place(cx),
                };
                let (name, place) = (name?, place?);
                let shown = shown_name_at(name.clone(), &place);
                if let Some(taken) = runtime_name_refused(&others, Some(&was), &shown) {
                    self.runtime_name.error = Some(taken.into());
                    return None;
                }
                Some(PageEvent::EditRuntime {
                    workspace,
                    runtime,
                    name,
                    place,
                })
            }
        }
    }

    /// The place of the runtime the shown fields make, each checked: this
    /// computer, or another machine with the SSH fields; `None` when one is
    /// refused, with every refusal under its field.
    fn place(&mut self, cx: &App) -> Option<Place> {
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
            return Some(Place::ThisComputer);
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
        Some(Place::Ssh(runtime))
    }

    /// The form; `running` whether an operation runs.
    pub(super) fn render(&self, running: bool, cx: &Context<WorkspacesPage>) -> impl IntoElement {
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
            FormKind::Rename { title, .. } | FormKind::EditRuntime { title, .. } => {
                (title.clone().into(), SAVE_ID, SAVE_LABEL)
            }
            FormKind::AddRuntime { title, .. } => {
                (title.clone().into(), ADD_RUNTIME_ID, ADD_RUNTIME_BUTTON)
            }
        };
        let saving = self.saving;
        let primary_label = if saving { SAVING_LABEL } else { primary_label };
        let is_new = self.is_new();
        let has_group = self.has_runtime_group();
        let is_rename = matches!(self.kind, FormKind::Rename { .. });
        let name = matches!(self.kind, FormKind::New | FormKind::Rename { .. }).then(|| {
            text_field(
                &self.name,
                (NAME_LABEL, NAME_INPUT_ID, NAME_ERROR_ID),
                None,
                &paint,
            )
        });
        let mut runtime_name = (!is_rename).then(|| {
            text_field(
                &self.runtime_name,
                (
                    RUNTIME_NAME_LABEL,
                    RUNTIME_NAME_INPUT_ID,
                    RUNTIME_NAME_ERROR_ID,
                ),
                None,
                &paint,
            )
        });
        // A runtime's kind is chosen when it is made. The Edit form's line
        // says it with its own word, so it has no caption. The Rename form
        // has neither.
        let mut kind = (!is_rename).then(|| {
            let kind = if has_group {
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
                .gap_1p5()
                .when(has_group, |this| {
                    this.child(caption(RUNTIME_LABEL, paint.muted))
                })
                .child(kind)
        });
        // The runtime's group, built once for the New form and the Add form:
        // its name, the choice of where, and the SSH fields. In the New form
        // it is a group named and captioned `First runtime`, with a line
        // under the caption; in the Add form, which is its group, it has
        // neither. The Edit form has the same parts, loose.
        let group = has_group.then(|| {
            let fields = v_flex()
                .gap_3()
                .children(runtime_name.take())
                .children(kind.take())
                .child(self.isolation_choice(&paint, cx))
                .when(self.ssh, |this| this.child(self.ssh_fields(&paint, cx)));
            if is_new {
                v_flex()
                    .id(RUNTIME_GROUP_ID)
                    .role(Role::Group)
                    .test_support()
                    .aria_label(FIRST_RUNTIME_CAPTION)
                    .aria_description(MORE_RUNTIMES_LATER_TEXT)
                    .gap_3()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(caption(FIRST_RUNTIME_CAPTION, paint.muted))
                            .child(
                                Label::new(MORE_RUNTIMES_LATER_TEXT)
                                    .id(RUNTIME_GROUP_NOTE_ID)
                                    .text_xs()
                                    .text_color(paint.muted),
                            ),
                    )
                    .child(fields)
                    .into_any_element()
            } else {
                v_flex()
                    .id(RUNTIME_GROUP_ID)
                    .gap_3()
                    .child(fields)
                    .into_any_element()
            }
        });
        // The runtime's `Check the machine`, with the SSH fields, between
        // `Cancel` and the primary button, and the line that says why it is
        // disabled while an operation runs.
        let checks = has_group && self.ssh;
        let check_button = checks.then(|| {
            Button::new(CHECK_BUTTON_ID)
                .label(CHECK_LABEL)
                .accessibility_label(self.check_button_name(cx))
                .outline()
                .small()
                .disabled(running)
                .on_click(cx.listener(|page, _, window, cx| page.check_form(window, cx)))
        });
        let busy =
            (checks && running).then(|| status(FORM_BUSY_ID, ONE_OPERATION_TEXT, paint.muted));
        v_flex()
            .id(FORM_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(title.clone())
            .key_context(FORM_KEY_CONTEXT)
            .on_action(cx.listener(|page, _: &CloseForm, _, cx| page.cancel_form(cx)))
            .w_full()
            .gap_3()
            .p_4()
            .rounded_md()
            .border_1()
            .border_color(border)
            .child(pane_heading(FORM_TITLE_ID, title, foreground))
            .children(name)
            .children(group)
            .children(runtime_name)
            .children(kind)
            // The Rename form is never on another machine.
            .when(self.ssh && !has_group, |this| {
                this.child(self.ssh_fields(&paint, cx))
            })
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
                                        .disabled(saving)
                                        .on_click(
                                            cx.listener(|page, _, _, cx| page.cancel_form(cx)),
                                        ),
                                )
                                .children(check_button)
                                .child(
                                    Button::new(primary_id)
                                        .label(primary_label)
                                        .primary()
                                        .small()
                                        // A create for another machine asks
                                        // Install's question next, which no
                                        // operation under way would let run:
                                        // the line under the buttons says so.
                                        .disabled((checks && running) || saving)
                                        .on_click(cx.listener(|page, _, window, cx| {
                                            page.submit_form(window, cx)
                                        })),
                                ),
                        )
                        .children(busy)
                        .when_some(self.error.clone(), |this, text| {
                            this.child(status(FORM_ERROR_ID, text, paint.danger))
                        }),
                ),
            )
    }

    /// The choice of the runtime's kind, in the New form and the Add form. In
    /// the Add form of a Workspace that has a runtime on this computer,
    /// `This computer` is drawn disabled, no Tab stop, with the sentence that
    /// says why under it, which also describes it.
    fn where_choice(&self, paint: &Paint, cx: &Context<WorkspacesPage>) -> impl IntoElement {
        let (here, there) = (cx.entity().downgrade(), cx.entity().downgrade());
        let taken = self.local_taken();
        let reason: Option<SharedString> = self
            .local_refusal
            .clone()
            .or_else(|| taken.then(|| THIS_COMPUTER_TAKEN_TEXT.into()));
        let described = reason.clone();
        arrow_keys(radio_group(WHERE_ID, RUNTIME_LABEL), Group::Where, cx)
            .gap_1()
            .child(
                self.where_local.wrap(
                    v_flex()
                        .gap_1()
                        .child(
                            choice(WHERE_LOCAL_ID, THIS_COMPUTER, !self.ssh, (1, 2), paint)
                                .track_focus(&self.where_radios[0])
                                .disabled(taken)
                                .when(taken, |radio| radio.opacity(DISABLED_OPACITY))
                                .when_some(described, |radio, text| radio.aria_description(text))
                                .on_change(move |_, _, window, cx| {
                                    let _ = here.update(cx, |page, cx| {
                                        page.choose_where(false, window, cx)
                                    });
                                }),
                        )
                        .when_some(reason, |this, text| {
                            this.child(
                                Label::new(text)
                                    .id(WHERE_LOCAL_REASON_ID)
                                    .text_xs()
                                    .text_color(paint.muted),
                            )
                        }),
                ),
            )
            .child(
                self.where_ssh.wrap(
                    choice(WHERE_SSH_ID, ANOTHER_MACHINE, self.ssh, (2, 2), paint)
                        .track_focus(&self.where_radios[1])
                        .on_change(move |_, _, window, cx| {
                            let _ =
                                there.update(cx, |page, cx| page.choose_where(true, window, cx));
                        }),
                ),
            )
    }

    /// The choice of how the runtime's agents are kept apart, under the
    /// runtime's kind, in the New form and the Add form: Worktree first, or
    /// Container. For either kind of runtime.
    fn isolation_choice(&self, paint: &Paint, cx: &Context<WorkspacesPage>) -> impl IntoElement {
        let (worktree, container) = (cx.entity().downgrade(), cx.entity().downgrade());
        let chosen = self.isolation;
        v_flex()
            .gap_1p5()
            .child(caption(AGENT_ISOLATION_LABEL, paint.muted))
            .child(
                arrow_keys(
                    radio_group(FORM_ISOLATION_ID, AGENT_ISOLATION_LABEL),
                    Group::Isolation,
                    cx,
                )
                .gap_1()
                .child(
                    self.isolation_worktree.wrap(
                        choice(
                            FORM_ISOLATION_WORKTREE_ID,
                            WORKTREE_LABEL,
                            chosen == Isolation::Worktree,
                            (1, 2),
                            paint,
                        )
                        .track_focus(&self.isolation_radios[0])
                        .on_change(move |_, _, _, cx| {
                            let _ = worktree.update(cx, |page, cx| {
                                page.choose_isolation(Isolation::Worktree, cx)
                            });
                        }),
                    ),
                )
                .child(
                    self.isolation_container.wrap(
                        choice(
                            FORM_ISOLATION_CONTAINER_ID,
                            CONTAINER_LABEL,
                            chosen == Isolation::Container,
                            (2, 2),
                            paint,
                        )
                        .track_focus(&self.isolation_radios[1])
                        .on_change(move |_, _, _, cx| {
                            let _ = container.update(cx, |page, cx| {
                                page.choose_isolation(Isolation::Container, cx)
                            });
                        }),
                    ),
                ),
            )
    }

    /// The SSH fields of a runtime on another machine, in the design's
    /// order, as a group ([`SSH_FIELDS_ID`]) named as the choice above it
    /// ([`ANOTHER_MACHINE`]); for the runtime the shell shows drawn disabled, under
    /// the line that says why, which also describes the group: the kit's
    /// text field does not tell assistive technology that it is disabled,
    /// and here it is no Tab stop, so entering the group says why.
    fn ssh_fields(&self, paint: &Paint, cx: &Context<WorkspacesPage>) -> impl IntoElement {
        v_flex()
            .id(SSH_FIELDS_ID)
            .role(Role::Group)
            .aria_label(ANOTHER_MACHINE)
            .test_support()
            .gap_3()
            .when(self.keeps_place(), |this| {
                this.aria_description(SHOW_ANOTHER_FIRST).child(
                    Label::new(SHOW_ANOTHER_FIRST)
                        .id(SSH_FIELDS_REASON_ID)
                        .text_sm()
                        .text_color(paint.muted),
                )
            })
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
            // What checking the machine says, under the fields.
            .when_some(self.check.as_ref(), |this, state| {
                this.child(check_list(state, cx.background_executor().now(), cx))
            })
    }

    /// HTTPS, with its port while it is chosen, or always the port-forward;
    /// each choice with its text under it. For the runtime the shell shows neither
    /// can be chosen, nor is a Tab stop.
    fn connection_choice(&self, paint: &Paint, cx: &Context<WorkspacesPage>) -> impl IntoElement {
        let (https, forward) = (cx.entity().downgrade(), cx.entity().downgrade());
        let disabled = self.keeps_place();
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
                            .disabled(disabled)
                            .when(disabled, |radio| radio.opacity(DISABLED_OPACITY))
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
                        .disabled(disabled)
                        .when(disabled, |radio| radio.opacity(DISABLED_OPACITY))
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
    /// the page says [`PageEvent::Create`] (the New form),
    /// [`PageEvent::Rename`] (the Rename form) or [`PageEvent::EditRuntime`]
    /// (the Edit form) with the names trimmed and the runtime's place the
    /// fields make.
    ///
    /// On a refusal the first field refused, top to bottom, takes the focus
    /// and is scrolled into view with room for its refusal below it.
    ///
    /// The New form with "Another machine, over SSH" chosen sends nothing
    /// while an operation runs, by its button (disabled then) or by Enter in
    /// a field: its create is followed by Install's question, and the line
    /// under the buttons says to wait ([`ONE_OPERATION_TEXT`]).
    pub(super) fn submit_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let running = self.busy.running;
        let Some(form) = self.form.as_mut() else {
            return;
        };
        if form.saving {
            tracing::debug!("not sending the change again: the first is being saved");
            return;
        }
        if running && form.has_runtime_group() && form.ssh {
            tracing::debug!("not creating or adding: another operation runs");
            return;
        }
        form.error = None;
        let event = form.read(cx);
        match &event {
            Some(PageEvent::Create { .. }) => tracing::debug!("create, from the start page"),
            Some(PageEvent::AddRuntime { workspace, .. }) => {
                tracing::debug!(workspace = %workspace, "add a runtime, from the start page")
            }
            Some(PageEvent::Rename { id, .. }) => {
                tracing::debug!(workspace = %id, "rename, from the start page")
            }
            Some(PageEvent::EditRuntime { workspace, .. }) => {
                tracing::debug!(workspace = %workspace, "a runtime's edit, from the start page")
            }
            Some(_) => {}
            None => tracing::debug!("a field of the form is refused"),
        }
        let refused = form
            .first_refused()
            .map(|field| (field.input.clone(), field.part.drawn.0.get()));
        if let Some((input, drawn)) = refused {
            input.update(cx, |input, cx| input.focus(window, cx));
            self.reveal(drawn, REFUSAL_ROOM, cx);
        }
        if let Some(event) = event {
            if let Some(form) = self.form.as_mut() {
                form.saving = true;
            }
            cx.emit(event);
        }
        cx.notify();
    }

    /// The form's Cancel and Escape: closes the form unless its change
    /// waits for the root's answer.
    pub fn cancel_form(&mut self, cx: &mut Context<Self>) {
        if self.form.as_ref().is_some_and(WorkspaceForm::is_saving) {
            tracing::debug!("not closing the form: its change is being saved");
            return;
        }
        self.close_form(cx);
    }

    /// The New form's `Check the machine`: the runtime's fields are checked
    /// as Create checks them; each refusal shows under its field, the first
    /// of them takes the focus (never a refusal under the Workspace's name
    /// left from a Create), and nothing is asked. Else the page says
    /// [`PageEvent::Check`], and the list shows what the root says of it.
    pub(super) fn check_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self
            .form
            .as_mut()
            .filter(|form| form.has_runtime_group() && !form.saving)
        else {
            return;
        };
        match form.check_target(cx) {
            Some(target) => {
                form.check_asked = true;
                self.ask_check(target, cx);
            }
            None => {
                tracing::debug!("a field of the form is refused");
                let refused = form
                    .first_refused_of_runtime()
                    .map(|field| (field.input.clone(), field.part.drawn.0.get()));
                if let Some((input, drawn)) = refused {
                    input.update(cx, |input, cx| input.focus(window, cx));
                    self.reveal(drawn, REFUSAL_ROOM, cx);
                }
            }
        }
        cx.notify();
    }

    /// A field's refusal goes once it changes, and so does the check's
    /// list. A change of the SSH destination is the runtime name's new
    /// placeholder.
    fn field_changed(&mut self, name: FieldName, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            if form.field_mut(name).error.take().is_some() {
                cx.notify();
            }
            if form.clear_check() {
                cx.notify();
            }
            if name == FieldName::Destination {
                form.show_runtime_default(window, cx);
            }
        }
    }

    /// The New form's choice: on another machine (`ssh`), or on this
    /// computer. The runtime name's placeholder follows it; the check's
    /// list goes.
    fn choose_where(&mut self, ssh: bool, window: &mut Window, cx: &mut Context<Self>) {
        // `This computer` is never chosen again once the Workspace has a
        // runtime there.
        if let Some(form) = self
            .form
            .as_mut()
            .filter(|form| form.has_runtime_group() && (ssh || !form.local_taken()))
        {
            if form.ssh != ssh {
                form.clear_check();
            }
            form.local_refusal = None;
            form.ssh = ssh;
            form.show_runtime_default(window, cx);
            cx.notify();
        }
    }

    /// The New form's and the Add form's Agent isolation: Worktree or
    /// Container.
    fn choose_isolation(&mut self, isolation: Isolation, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut().filter(|form| form.has_runtime_group()) {
            form.isolation = isolation;
            cx.notify();
        }
    }

    /// The connection: HTTPS (`https`), or always the port-forward. The
    /// check's list goes.
    fn choose_connection(&mut self, https: bool, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            if form.https != https {
                form.clear_check();
            }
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
        // With one choice left to make, an arrow key moves nowhere.
        if group == Group::Where && form.local_taken() {
            return;
        }
        let radios = match group {
            Group::Where => &form.where_radios,
            Group::Isolation => &form.isolation_radios,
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
            Group::Where => self.choose_where(next == 1, window, cx),
            Group::Isolation => self.choose_isolation(
                if next == 1 {
                    Isolation::Container
                } else {
                    Isolation::Worktree
                },
                cx,
            ),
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
        .disabled(field.disabled)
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
            .when_some(field.error.clone(), |this, text| {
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
