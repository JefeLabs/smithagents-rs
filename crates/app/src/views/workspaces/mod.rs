//! The start page: the list of Workspaces, inside the main window
//! ([`WorkspacesPage`]). The window's root view
//! ([`AppRoot`](crate::app_root::AppRoot)) owns it and draws it over the
//! shell, below the title bar, while it is shown.
//!
//! The page only says what was chosen ([`PageEvent`]); the root acts on it,
//! outside any update of the shell, since opening a Workspace drops the
//! shell.
//!
//! From the top: `Back to <name>` (the open Workspace's); the heading and
//! the sentence that says what a Workspace is, with `New Workspace` beside
//! them; what loading the list at launch found (when there is something to
//! say: it was set aside, or its changes are not saved); the New, Rename or
//! Edit form while one is open; why the last remove failed (when it did);
//! then one card per Workspace. A card has the Workspace's name, `Open`
//! (`Back to it` on the open one, no button when its first runtime cannot
//! be used) and its menu ([`workspace_menu`](crate::workspace_vm::workspace_menu)):
//! `Rename…`, which opens the Rename form, and `Remove…`, which asks first
//! ([`remove`]) and says what stays of each runtime: of one on this computer
//! the Workspace's folder, of one on another machine its daemon and its home
//! there. Under them, `Runtimes` when there are two or more, then one row
//! per runtime: its line, a note under it in words when this version does
//! not use it or cannot, and, on the runtime this version uses, its menu,
//! whose `Edit…` opens the runtime's Edit form. A runtime on another
//! machine's menu also has, after a separator, `Check the machine`, which
//! shows the check in the page's panel ([`check`]), above the cards and
//! under the form.
//!
//! The page runs one operation at a time, which the root says
//! ([`WorkspacesPage::set_busy`]): while one runs, the New form's `Check the
//! machine`, the runtimes' `Check the machine` and the panel's `Check again`
//! are disabled, the form and the menus saying why
//! ([`ONE_OPERATION_TEXT`]). Why the root refused an operation shows above
//! the cards ([`WorkspacesPage::operation_failed`]).
//!
//! The Tab key goes through a card in that order: `Open`, the Workspace's
//! menu button, then the runtime's menu button.
//!
//! Every shell has a Workspace card at the top of its left pane
//! ([`WorkspaceCard`]), under the page while it shows; its menu opens a
//! Workspace, the page with its New form, or the page.

mod card;
mod check;
mod form;
mod remove;

pub use card::{
    workspace_choice_id, WorkspaceCard, CARD_DOT_ID, CARD_ID, CARD_MARKER_ID, CARD_NAME_ID,
    CARD_RUNTIME_ID, CARD_RUNTIME_MARK_ID, NEW_WORKSPACE_ITEM_ID, RUNTIME_INFO_ID,
    WORKSPACES_ITEM_ID,
};
pub use check::{
    check_line_id, CHECK_AGAIN_ID, CHECK_ID, CHECK_RUNNING_ID, CHECK_TITLE_ID, PANEL_CLOSE_ID,
};
pub use form::{
    CloseForm, ADDRESS_ERROR_ID, ADDRESS_INPUT_ID, CANCEL_FORM_ID, CONNECTION_FORWARD_ID,
    CONNECTION_HTTPS_ID, CONNECTION_ID, CREATE_ID, DESTINATION_ERROR_ID, DESTINATION_HELP_ID,
    DESTINATION_INPUT_ID, FORM_ERROR_ID, FORM_ID, FORM_KEY_CONTEXT, FORM_TITLE_ID, FORWARD_HELP_ID,
    HOME_ERROR_ID, HOME_HELP_ID, HOME_INPUT_ID, HTTPS_HELP_ID, HTTPS_PORT_ERROR_ID,
    HTTPS_PORT_INPUT_ID, LISTEN_ERROR_ID, LISTEN_INPUT_ID, NAME_ERROR_ID, NAME_INPUT_ID,
    RUNTIME_NAME_ERROR_ID, RUNTIME_NAME_INPUT_ID, SAVE_ID, SSH_FIELDS_ID, SSH_FIELDS_REASON_ID,
    SSH_PORT_ERROR_ID, SSH_PORT_INPUT_ID, WHERE_ID, WHERE_LOCAL_ID, WHERE_SSH_ID,
};
pub use form::{CHECK_BUTTON_ID, FORM_BUSY_ID};
pub use remove::{REMOVE_CANCEL_ID, REMOVE_CONFIRM_ID, REMOVE_DESCRIPTION_ID, REMOVE_TITLE_ID};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, Anchor, Bounds, Context, ElementId, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Role, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window,
};

use crate::check_vm::{CheckState, CheckTarget, CHECK_LABEL, ONE_OPERATION_TEXT};
use crate::views::pane_heading;
use crate::workspace_vm::{
    back_label, runtime_menu_label, workspace_menu_label, RuntimeRowVm, WorkspaceRowVm, EDIT_LABEL,
    NEW_WORKSPACE_LABEL, PAGE_INTRO, PAGE_TITLE, REMOVE_LABEL, RENAME_LABEL,
};
use crate::workspaces::{Place, RuntimeId, WorkspaceId};
use check::Panel;
use form::{Part, WorkspaceForm};
use remove::confirm_remove;

/// Key context of the page, for its key bindings (Escape closes it, see
/// [`crate::app_root::init`]).
pub const KEY_CONTEXT: &str = "WorkspacesPage";
/// Element id of the page.
pub const PAGE_ID: &str = "workspaces-page";
/// Element id of the heading.
pub const HEADING_ID: &str = "workspaces-heading";
/// Element id of the sentence under the heading.
pub const INTRO_ID: &str = "workspaces-intro";
/// Element id of the `Back to <name>` button.
pub const BACK_ID: &str = "workspaces-back";
/// Element id of what loading the list at launch found: it was set aside,
/// or its changes are not saved (a status; absent when there is nothing to
/// say).
pub const NOTICE_ID: &str = "workspaces-notice";
/// Element id of why the last remove failed, above the rows (a status;
/// absent when there is nothing to say).
pub const REMOVE_ERROR_ID: &str = "workspace-remove-error";
/// Element id of the list of Workspaces.
pub const LIST_ID: &str = "workspaces-list";
/// Element id of a Workspace's name, inside its card ([`workspace_row_id`]).
pub const ROW_NAME_ID: &str = "workspace-row-name";
/// Element id of a runtime row's line, inside the row ([`runtime_row_id`]).
pub const ROW_LINE_ID: &str = "workspace-row-line";
/// Element id of the note under a runtime row's line, inside the row
/// (absent when there is nothing to say).
pub const ROW_NOTE_ID: &str = "workspace-row-note";
/// Element id of the caption over a Workspace's runtimes, inside its card
/// (absent with one runtime).
pub const RUNTIMES_CAPTION_ID: &str = "workspace-runtimes-caption";
/// Element id of `New Workspace`, which opens the New form.
pub const NEW_WORKSPACE_ID: &str = "new-workspace";
/// Element id of why the last operation was refused, above the cards (a
/// status; absent when there is nothing to say).
pub const OPERATION_ERROR_ID: &str = "workspace-operation-error";

/// Element id of Workspace `id`'s card.
pub fn workspace_row_id(id: &WorkspaceId) -> ElementId {
    ElementId::Name(format!("workspace-row-{id}").into())
}

/// Element id of Workspace `id`'s `Open` (or `Back to it`) button.
pub fn workspace_open_id(id: &WorkspaceId) -> ElementId {
    ElementId::Name(format!("workspace-open-{id}").into())
}

/// Element id of the button that opens Workspace `id`'s menu.
pub fn workspace_menu_id(id: &WorkspaceId) -> ElementId {
    ElementId::Name(format!("workspace-menu-{id}").into())
}

/// Element id of the row of the runtime at `index` (from 0) of Workspace
/// `workspace`, inside its card.
pub fn runtime_row_id(workspace: &WorkspaceId, index: usize) -> ElementId {
    ElementId::Name(format!("workspace-runtime-{workspace}-{index}").into())
}

/// Element id of the button that opens the menu of the runtime at `index`
/// of Workspace `workspace`.
pub fn runtime_menu_id(workspace: &WorkspaceId, index: usize) -> ElementId {
    ElementId::Name(format!("workspace-runtime-menu-{workspace}-{index}").into())
}

/// What the owner chose on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEvent {
    /// A card's `Open`, or `Back to it` on the open Workspace.
    Open(WorkspaceId),
    /// `Back to <name>`.
    Back,
    /// The New form's `Create Workspace`, with a name already checked and
    /// trimmed ([`crate::workspace_vm::validate_name`]), its first runtime's
    /// name checked and trimmed
    /// ([`crate::workspace_vm::validate_runtime_name`]; `None` when blank),
    /// and the place of that runtime its fields make, each checked.
    Create {
        name: String,
        runtime_name: Option<String>,
        place: Place,
    },
    /// The Rename form's `Save`, with a name checked as Create's.
    Rename { id: WorkspaceId, name: String },
    /// A runtime's Edit form's `Save`: the runtime `runtime` of Workspace
    /// `workspace` gets the name `name`, checked and trimmed
    /// ([`crate::workspace_vm::validate_runtime_name`]; `None` when blank),
    /// and the place `place` its fields make, each checked, of the kind it
    /// has.
    EditRuntime {
        workspace: WorkspaceId,
        runtime: RuntimeId,
        name: Option<String>,
        place: Place,
    },
    /// The question's `Remove`: Workspace `id` leaves the list.
    Remove(WorkspaceId),
    /// The New form's `Check the machine` (its fields checked as Create's),
    /// a row's, or `Check again`.
    Check(CheckTarget),
    /// A panel's `Close`: its operation has ended.
    ClosePanel,
}

/// What the page disables things by: whether an operation runs, the
/// Workspaces whose runtime a run holds, and whether another app process
/// holds the app home, so that this one runs nothing that changes a machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Busy {
    pub running: bool,
    pub held: Vec<WorkspaceId>,
    pub runs_elsewhere: bool,
}

/// The room kept around a part of the form scrolled into view.
const REVEAL_MARGIN: Pixels = px(8.);

/// The start page. It shows what it was last given ([`WorkspacesPage::set_list`]).
pub struct WorkspacesPage {
    focus: FocusHandle,
    /// The page's scroll position: the open form scrolls its parts into
    /// view with it ([`WorkspacesPage::reveal`]).
    scroll: ScrollHandle,
    /// Whether the window was active in the frame before the last one drawn,
    /// and in the last: a focus that "enters" a part as the window becomes
    /// active again did not move ([`WorkspacesPage::focus_moved_in_window`]).
    window_active: (bool, bool),
    rows: Vec<WorkspaceRowVm>,
    /// The open Workspace's name, for the way back.
    open_name: String,
    /// What loading the list at launch found.
    notice: Option<String>,
    /// The New, Rename or Edit form, while one is open.
    form: Option<WorkspaceForm>,
    /// A form was just shown: the first part the focus enters is scrolled
    /// into view once, whatever moved the focus there (a Rename chosen with
    /// the pointer from a card far down opens the form out of view).
    reveal_shown_form: bool,
    /// Why the last remove failed, until the rows are given again.
    remove_error: Option<String>,
    /// What the root runs, as it last said.
    busy: Busy,
    /// A row's check, while it is shown.
    panel: Option<Panel>,
    /// The panel's own focus, which it takes as it is shown.
    panel_focus: FocusHandle,
    /// The panel, scrolled into view as it is shown.
    panel_part: Part,
    /// Why the last operation was refused, until the rows are given again.
    operation_error: Option<String>,
}

impl WorkspacesPage {
    /// The page of the Workspaces; the root gives it its cards.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            window_active: (false, false),
            rows: Vec::new(),
            open_name: String::new(),
            notice: None,
            form: None,
            reveal_shown_form: false,
            remove_error: None,
            busy: Busy::default(),
            panel: None,
            panel_focus: cx.focus_handle(),
            panel_part: Part::new(window, cx),
            operation_error: None,
        }
    }

    /// The New form: an empty name, focused. It takes the place of a Rename
    /// or an Edit form; a New form already open stays, with what was typed
    /// in it, and takes the focus (the card's "New Workspace…" while it is
    /// open).
    pub fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_ref().filter(|form| form.is_new()) {
            tracing::debug!("the New Workspace form is already open");
            form.focus(window, cx);
            return;
        }
        tracing::debug!("opening the New Workspace form");
        let form = WorkspaceForm::new(window, cx);
        self.show_form(form, window, cx);
    }

    /// The Rename form of Workspace `id`: the title "Rename <title_name>",
    /// the name field filled in with `value` and focused, "Save" and
    /// "Cancel". `title_name` is the Workspace's name as its card shows it
    /// (its id when nothing of the name is left); `value` is the name as
    /// shown, empty then. It takes the place of another form already open;
    /// the Rename form of `id` already open stays, with what was typed in
    /// it, and takes the focus.
    pub fn open_rename(
        &mut self,
        id: &WorkspaceId,
        title_name: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self.form.as_ref().filter(|form| form.renames() == Some(id)) {
            tracing::debug!(workspace = %id, "the Rename form is already open");
            form.focus(window, cx);
            return;
        }
        tracing::debug!(workspace = %id, "opening the Rename form");
        let form = WorkspaceForm::rename(id.clone(), title_name, value, window, cx);
        self.show_form(form, window, cx);
    }

    /// The Edit form of the runtime of `row`, of Workspace `workspace`: the
    /// title "Edit <its shown name>", its `Runtime name` filled in with its
    /// name as shown (empty when it has none) and focused, its kind as a
    /// line, the SSH fields filled in for another machine, "Save" and
    /// "Cancel". The form keeps what the row holds as it opens: the
    /// runtime's id, its kind, and the other runtimes' shown names. It takes
    /// the place of another form already open; the Edit form of that
    /// runtime already open stays, with what was typed in it, and takes the
    /// focus. A row with no runtime this version uses opens nothing. On the
    /// open Workspace, as the cards last given say it is, the form changes
    /// the name only: its SSH fields are drawn disabled.
    pub fn open_edit_runtime(
        &mut self,
        workspace: &WorkspaceId,
        row: &RuntimeRowVm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(runtime) = &row.runtime else {
            tracing::debug!(workspace = %workspace, "no runtime this version uses to edit");
            return;
        };
        let open = self
            .form
            .as_ref()
            .filter(|form| form.edits_runtime() == Some((workspace, &runtime.id)));
        if let Some(form) = open {
            tracing::debug!(workspace = %workspace, "the runtime's Edit form is already open");
            form.focus(window, cx);
            return;
        }
        tracing::debug!(workspace = %workspace, "opening a runtime's Edit form");
        let open = self
            .rows
            .iter()
            .any(|listed| &listed.id == workspace && listed.is_open);
        let form = WorkspaceForm::edit_runtime(workspace.clone(), row, runtime, open, window, cx);
        self.show_form(form, window, cx);
    }

    fn show_form(&mut self, form: WorkspaceForm, window: &mut Window, cx: &mut Context<Self>) {
        form.focus(window, cx);
        self.form = Some(form);
        self.reveal_shown_form = true;
        cx.notify();
    }

    /// The form stays open with `text` under its buttons.
    pub fn form_failed(&mut self, text: String, cx: &mut Context<Self>) {
        match self.form.as_mut() {
            Some(form) => {
                form.set_error(text);
                cx.notify();
            }
            None => tracing::debug!("a create, a rename or an edit failed with no form open"),
        }
    }

    /// Says `text` above the rows: why the remove the question confirmed
    /// failed. It goes when the rows are given again.
    pub fn remove_failed(&mut self, text: String, cx: &mut Context<Self>) {
        self.remove_error = Some(text);
        cx.notify();
    }

    /// The question's `Remove`: the page says [`PageEvent::Remove`].
    fn remove_confirmed(&mut self, id: WorkspaceId, cx: &mut Context<Self>) {
        tracing::debug!(workspace = %id, "remove, from the start page");
        cx.emit(PageEvent::Remove(id));
    }

    /// What the root runs. Once nothing runs, what still showed a check
    /// running goes (it ended without an answer: the runner went, or its
    /// work failed): the New form's list, and the panel.
    pub fn set_busy(&mut self, busy: Busy, cx: &mut Context<Self>) {
        if !busy.running {
            if let Some(form) = self.form.as_mut() {
                form.check_ended();
            }
            let running = |panel: &Panel| matches!(panel.state, CheckState::Running { .. });
            if self.panel.as_ref().is_some_and(running) {
                tracing::debug!("a row's check ended without an answer");
                self.panel = None;
            }
        }
        self.busy = busy;
        cx.notify();
    }

    /// The New form's list (no-op without a New form). Only a check that
    /// form asked for is shown, and only until one of its fields changes:
    /// what a check says of values no longer in the form is never shown.
    pub fn show_form_check(&mut self, state: CheckState, cx: &mut Context<Self>) {
        match self.form.as_mut().filter(|form| form.is_new()) {
            Some(form) => {
                if form.show_check(state) {
                    cx.notify();
                }
            }
            None => tracing::debug!("a check of the machine for a New form no longer open"),
        }
    }

    /// A row's check, in the page's panel, above the cards; it takes the
    /// place of another panel. Shown for another runtime than the panel was,
    /// it is scrolled into view as it takes the focus.
    pub fn show_check(
        &mut self,
        target: CheckTarget,
        title: String,
        state: CheckState,
        cx: &mut Context<Self>,
    ) {
        let new = self
            .panel
            .as_ref()
            .is_none_or(|panel| panel.target != target);
        if new {
            // As a form just shown is: the first part the focus enters.
            self.reveal_shown_form = true;
        }
        // The title is `check_title` of that name.
        let name = self.target_name(&target).unwrap_or_else(|| {
            let prefix = format!("{CHECK_LABEL}: ");
            title.strip_prefix(&prefix).unwrap_or(&title).to_owned()
        });
        self.panel = Some(Panel {
            target,
            title,
            name,
            state,
        });
        cx.notify();
    }

    /// The shown name of the runtime `target` is of: the New form's, or a
    /// row's as the cards last given hold it.
    fn target_name(&self, target: &CheckTarget) -> Option<String> {
        match target {
            CheckTarget::New { name, .. } => Some(name.clone()),
            CheckTarget::Listed { workspace, runtime } => self
                .rows
                .iter()
                .filter(|row| &row.id == workspace)
                .flat_map(|row| &row.runtimes)
                .find(|row| row.runtime.as_ref().is_some_and(|it| &it.id == runtime))
                .map(|row| row.shown.clone()),
        }
    }

    /// Takes the panel away. When the focus was in it, the root gives it to
    /// the page (its focus-lost guard).
    pub fn close_panel(&mut self, cx: &mut Context<Self>) {
        if self.panel.take().is_some() {
            tracing::debug!("closing the start page's panel");
            cx.notify();
        }
    }

    /// A line above the cards: why the last operation was refused; it goes
    /// with the next list.
    pub fn operation_failed(&mut self, text: String, cx: &mut Context<Self>) {
        self.operation_error = Some(text);
        cx.notify();
    }

    /// `Check the machine` of a row or the panel's `Check again`: the page
    /// says [`PageEvent::Check`].
    fn ask_check(&mut self, target: CheckTarget, cx: &mut Context<Self>) {
        match &target {
            CheckTarget::Listed { workspace, .. } => {
                tracing::debug!(workspace = %workspace, "check a runtime's machine, from the start page")
            }
            CheckTarget::New { .. } => tracing::debug!("check the machine, from the New form"),
        }
        cx.emit(PageEvent::Check(target));
    }

    /// The panel takes the focus, when it is shown.
    fn focus_panel(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.is_some() {
            self.panel_focus.focus(window, cx);
        }
    }

    /// Gives the focus to the open form's first field while a form is open,
    /// else to the page.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.form {
            Some(form) => form.focus(window, cx),
            None => self.focus.focus(window, cx),
        }
    }

    /// Closes the open form, if there is one, and forgets what was typed in
    /// it.
    ///
    /// When the focus was in the form, the root gives it to the page (its
    /// focus-lost guard).
    pub fn close_form(&mut self, cx: &mut Context<Self>) {
        if self.form.take().is_some() {
            tracing::debug!("closing the start page's form");
            cx.notify();
        }
    }

    /// The cards, and the open Workspace's name for its Back button. What
    /// was said of a failed remove or of a refused operation goes. A Rename
    /// form whose Workspace is no longer listed goes, and so does an Edit
    /// form whose runtime is no longer the one its Workspace uses (found by
    /// its id, never by its place); one that stays checks its name against
    /// the other runtimes as they are listed now.
    pub fn set_list(
        &mut self,
        rows: Vec<WorkspaceRowVm>,
        open_name: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self.form.as_mut() {
            if !form.follow(&rows) {
                tracing::debug!("what the open form changes is no longer listed");
                self.form = None;
            }
        }
        self.rows = rows;
        self.open_name = open_name;
        self.remove_error = None;
        self.operation_error = None;
        cx.notify();
    }

    /// Whether a focus that entered a part of the form, as GPUI says at the
    /// end of a frame, moved there from another element of this window: the
    /// window was active already in the frame before. When the window
    /// becomes active again, GPUI says the focus entered where it was.
    fn focus_moved_in_window(&self) -> bool {
        self.window_active.0
    }

    /// Scrolls the page the least that shows all of `target`, where a part
    /// of the form was drawn in the last frame, with `room` more below it
    /// and a small margin around it; its top when it is taller than the
    /// page. Nothing when it was not drawn yet or is in view already.
    fn reveal(&mut self, target: Option<Bounds<Pixels>>, room: Pixels, cx: &mut Context<Self>) {
        let Some(target) = target else {
            return;
        };
        let view = self.scroll.bounds();
        let offset = self.scroll.offset();
        let (top, bottom) = (
            target.top() - REVEAL_MARGIN,
            target.bottom() + room + REVEAL_MARGIN,
        );
        // How far the page's content moves up: enough for the bottom, but
        // never so far that the top leaves the view.
        let mut shift = px(0.);
        if bottom > view.bottom() {
            shift = bottom - view.bottom();
        }
        if top - shift < view.top() {
            shift = top - view.top();
        }
        // The page clamps it to what it can scroll as it is drawn.
        let y = (offset.y - shift).min(px(0.));
        if y != offset.y {
            tracing::trace!("scrolling the start page to show the focused part of the form");
            self.scroll.set_offset(point(offset.x, y));
            cx.notify();
        }
    }

    /// Says `notice` once, above the rows: what loading the list at launch
    /// found; `None` says nothing.
    pub fn set_notice(&mut self, notice: Option<String>, cx: &mut Context<Self>) {
        self.notice = notice;
        cx.notify();
    }

    /// The card of `row`'s Workspace: its name, `Open` and its menu button on
    /// one line, then the caption over its runtimes when it has several, and
    /// one row per runtime.
    fn card(&self, row: &WorkspaceRowVm, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (foreground, muted) = (theme.foreground, theme.muted_foreground);
        let open = row.open_label.map(|label| {
            let id = row.id.clone();
            Button::new(workspace_open_id(&row.id))
                .label(label)
                // Named with its Workspace: "Open" alone is on every card.
                .accessibility_label(format!("{label} {}", row.name))
                .small()
                .when(row.is_open, |button| button.outline())
                .when(!row.is_open, |button| button.primary())
                .on_click(cx.listener(move |_, _, _, cx| {
                    tracing::debug!(workspace = %id, "open, from the start page");
                    cx.emit(PageEvent::Open(id.clone()));
                }))
        });
        let caption = row.runtimes_caption.map(|caption| {
            Label::new(caption)
                .id(RUNTIMES_CAPTION_ID)
                .text_xs()
                .text_color(muted)
        });
        let runtimes: Vec<_> = row
            .runtimes
            .iter()
            .map(|runtime| self.runtime_row(row, runtime, (foreground, muted), cx))
            .collect();
        v_flex()
            .id(workspace_row_id(&row.id))
            .role(Role::ListItem)
            .test_support()
            .aria_label(row.name.clone())
            .w_full()
            .gap_2()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_3()
                    .child(
                        div().flex_1().min_w_0().child(
                            Label::new(row.name.clone())
                                .id(ROW_NAME_ID)
                                .text_sm()
                                .truncate(),
                        ),
                    )
                    .children(open)
                    .child(workspace_menu_button(row, foreground, cx)),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .children(caption)
                    .children(runtimes),
            )
    }

    /// The row of `runtime`, of the Workspace of `row`: its line, the note
    /// under it in the muted tone, and its menu button at its end when it
    /// has a menu.
    fn runtime_row(
        &self,
        row: &WorkspaceRowVm,
        runtime: &RuntimeRowVm,
        (foreground, muted): (Hsla, Hsla),
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let note = runtime
            .note
            .map(|note| Label::new(note).id(ROW_NOTE_ID).text_xs().text_color(muted));
        let running = self.busy.running;
        let menu = runtime
            .menu
            .map(|_| runtime_menu_button(row, runtime, foreground, running, cx));
        h_flex()
            .id(runtime_row_id(&row.id, runtime.index))
            .test_support()
            .w_full()
            .items_center()
            .gap_3()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        Label::new(runtime.line.clone())
                            .id(ROW_LINE_ID)
                            .text_xs()
                            .text_color(foreground)
                            .truncate(),
                    )
                    .children(note),
            )
            .children(menu)
    }
}

/// The button that opens the menu of `row`'s Workspace, whose items open
/// the Rename form or the question before a remove. Both open after the
/// menu has closed and handed the focus back, so they keep the focus they
/// take.
fn workspace_menu_button(
    row: &WorkspaceRowVm,
    foreground: Hsla,
    cx: &Context<WorkspacesPage>,
) -> impl IntoElement {
    let page = cx.entity().downgrade();
    let row = row.clone();
    Button::new(workspace_menu_id(&row.id))
        .icon(Icon::new(IconName::Ellipsis).text_color(foreground))
        .ghost()
        .small()
        .accessibility_label(workspace_menu_label(&row.name))
        // At the card's right end: the menu opens to the left.
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            workspace_menu_items(menu, &row, &page)
        })
}

/// `row`'s Workspace's menu: the line that says why its items are
/// disabled, when they are, then `Rename…` and `Remove…` as
/// [`WorkspaceRowVm::menu`] has them.
fn workspace_menu_items(
    mut menu: PopupMenu,
    row: &WorkspaceRowVm,
    page: &WeakEntity<WorkspacesPage>,
) -> PopupMenu {
    if let Some(reason) = row.menu.reason {
        menu = menu.label(reason);
    }
    let (rename_page, rename_id) = (page.clone(), row.id.clone());
    let (name, value) = (row.name.clone(), row.edit_name.clone());
    menu = menu.item(
        PopupMenuItem::new(RENAME_LABEL)
            .disabled(!row.menu.rename)
            .on_click(move |_, window, cx| {
                let (page, id) = (rename_page.clone(), rename_id.clone());
                let (name, value) = (name.clone(), value.clone());
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |page, cx| {
                        page.open_rename(&id, &name, &value, window, cx)
                    });
                });
            }),
    );
    if let Some(enabled) = row.menu.remove {
        let (page, id, name) = (page.clone(), row.id.clone(), row.name.clone());
        let text = row.remove_text.clone();
        menu = menu.item(
            PopupMenuItem::new(REMOVE_LABEL)
                .disabled(!enabled)
                .on_click(move |_, window, cx| {
                    let (page, id, name, text) =
                        (page.clone(), id.clone(), name.clone(), text.clone());
                    window.defer(cx, move |window, cx| {
                        confirm_remove(page, id, &name, text, window, cx)
                    });
                }),
        );
    }
    menu
}

/// The button that opens the menu of `runtime`, of `row`'s Workspace, whose
/// `Edit…` opens the runtime's Edit form after the menu has closed;
/// `running` whether an operation runs.
fn runtime_menu_button(
    row: &WorkspaceRowVm,
    runtime: &RuntimeRowVm,
    foreground: Hsla,
    running: bool,
    cx: &Context<WorkspacesPage>,
) -> impl IntoElement {
    let page = cx.entity().downgrade();
    let (workspace, runtime) = (row.id.clone(), runtime.clone());
    Button::new(runtime_menu_id(&workspace, runtime.index))
        .icon(Icon::new(IconName::Ellipsis).text_color(foreground))
        .ghost()
        .small()
        .accessibility_label(runtime_menu_label(&runtime.shown, &row.name))
        // At the row's right end: the menu opens to the left.
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            runtime_menu_items(menu, &workspace, &runtime, running, &page)
        })
}

/// `runtime`'s menu: the line that says why its item is disabled, when it
/// is, then `Edit…` as [`RuntimeRowVm::menu`] has it. For a runtime on
/// another machine, after a separator: while an operation runs (`running`)
/// the line [`ONE_OPERATION_TEXT`], then `Check the machine`, disabled under
/// it, which shows the check in the panel and gives it the focus once the
/// menu has closed.
fn runtime_menu_items(
    mut menu: PopupMenu,
    workspace: &WorkspaceId,
    runtime: &RuntimeRowVm,
    running: bool,
    page: &WeakEntity<WorkspacesPage>,
) -> PopupMenu {
    let Some(items) = runtime.menu else {
        return menu;
    };
    if let Some(reason) = items.reason {
        menu = menu.label(reason);
    }
    let checked = runtime.runtime.as_ref().map(|it| CheckTarget::Listed {
        workspace: workspace.clone(),
        runtime: it.id.clone(),
    });
    let (page, workspace, runtime) = (page.clone(), workspace.clone(), runtime.clone());
    let check_page = page.clone();
    menu = menu.item(
        PopupMenuItem::new(EDIT_LABEL)
            .disabled(!items.edit)
            .on_click(move |_, window, cx| {
                let (page, workspace, runtime) = (page.clone(), workspace.clone(), runtime.clone());
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |page, cx| {
                        page.open_edit_runtime(&workspace, &runtime, window, cx)
                    });
                });
            }),
    );
    let Some(target) = checked.filter(|_| items.daemon) else {
        return menu;
    };
    menu = menu.separator();
    if running {
        menu = menu.label(ONE_OPERATION_TEXT);
    }
    menu.item(
        PopupMenuItem::new(CHECK_LABEL)
            .disabled(running)
            .on_click(move |_, window, cx| {
                let (page, target) = (check_page.clone(), target.clone());
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |page, cx| page.ask_check(target, cx));
                    // After the root has shown the panel, which the page's
                    // event reaches first.
                    window.defer(cx, move |window, cx| {
                        let _ = page.update(cx, |page, cx| page.focus_panel(window, cx));
                    });
                });
            }),
    )
}

impl Focusable for WorkspacesPage {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<PageEvent> for WorkspacesPage {}

impl Render for WorkspacesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // What the frame being drawn records too: GPUI tells the focus
        // listeners at its end.
        self.window_active = (self.window_active.1, window.is_window_active());
        let theme = cx.theme();
        let (background, foreground, muted) =
            (theme.background, theme.foreground, theme.muted_foreground);
        let notice = self.notice.clone().map(|text| {
            div()
                .id(NOTICE_ID)
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .text_sm()
                .text_color(foreground)
                .child(text)
        });
        let remove_error = self.remove_error.clone().map(|text| {
            div()
                .id(REMOVE_ERROR_ID)
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .text_sm()
                .text_color(theme.danger)
                .child(text)
        });
        let operation_error = self.operation_error.clone().map(|text| {
            div()
                .id(OPERATION_ERROR_ID)
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .text_sm()
                .text_color(theme.danger)
                .child(text)
        });
        let rows: Vec<_> = self.rows.iter().map(|row| self.card(row, cx)).collect();
        let running = self.busy.running;
        let form = self.form.as_ref().map(|form| form.render(running, cx));
        let now = cx.background_executor().now();
        let panel = self.panel.as_ref().map(|panel| {
            self.panel_part
                .wrap(panel.render(&self.panel_focus, running, now, cx))
        });
        // The form takes the button's place while it is open.
        let new_workspace = self.form.is_none().then(|| {
            Button::new(NEW_WORKSPACE_ID)
                .icon(Icon::new(IconName::Plus).text_color(foreground))
                .label(NEW_WORKSPACE_LABEL)
                .outline()
                .small()
                .on_click(cx.listener(|page, _, window, cx| page.open_form(window, cx)))
        });
        v_flex()
            .id(PAGE_ID)
            .test_support()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .bg(background)
            .text_color(foreground)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(720.))
                    .gap_4()
                    .px_6()
                    .py_4()
                    .child(
                        h_flex().child(
                            Button::new(BACK_ID)
                                .icon(Icon::new(IconName::ArrowLeft).text_color(foreground))
                                .label(back_label(&self.open_name))
                                .ghost()
                                .small()
                                .on_click(cx.listener(|_, _, _, cx| {
                                    tracing::debug!("back, from the start page");
                                    cx.emit(PageEvent::Back);
                                })),
                        ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .gap_3()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(pane_heading(HEADING_ID, PAGE_TITLE, foreground))
                                    .child(
                                        Label::new(PAGE_INTRO)
                                            .id(INTRO_ID)
                                            .text_sm()
                                            .text_color(muted),
                                    ),
                            )
                            .children(new_workspace),
                    )
                    .children(notice)
                    .children(form)
                    .children(panel)
                    .children(remove_error)
                    .children(operation_error)
                    .child(
                        v_flex()
                            .id(LIST_ID)
                            .role(Role::List)
                            .test_support()
                            .aria_label(PAGE_TITLE)
                            .w_full()
                            .gap_2()
                            .children(rows),
                    ),
            )
    }
}
