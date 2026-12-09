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
//! `Rename…`, which opens the Rename form, `Add runtime…`, which opens the
//! Add form of a runtime (disabled when it has as many as it may), and `Remove…`, which asks first
//! ([`remove`]) and says what stays of each runtime: of one on this computer
//! the Workspace's folder, of one on another machine its daemon and its home
//! there. Under them, `Runtimes` when there are two or more, then one row
//! per runtime: its line, a note under it in words when this version does
//! not use it or cannot, and, on a runtime this version uses, its menu,
//! whose `Edit…` opens the runtime's Edit form. A runtime on another
//! machine's menu also has, after a separator, `Check the machine`, which
//! shows the check in the page's panel ([`check`]), above the cards and
//! under the form, then `Upgrade…`, `Restart daemon…` and `Reinstall
//! daemon…`. Each of the three only says what was chosen
//! ([`PageEvent::Ask`]): the root has the page ask its question
//! ([`WorkspacesPage::ask_steps`]: Cancel is the default, and the
//! question's own button the only way on), and what that button confirms
//! runs as steps shown in the panel ([`steps`]), in the place of a check.
//! The menu's last item, `Show daemon log`, asks nothing, since it changes
//! nothing: the page says [`PageEvent::ShowLog`], and the root reads the end
//! of the daemon's log there and shows it in the panel ([`daemon_log`]), in
//! the place of a check or of steps. A failed "Start the daemon" offers the
//! same on its row ([`PageEvent::StepsLog`]); the steps are then kept aside,
//! and the log's `Close` shows them again. The log's lines are held by
//! that panel alone and go with it: at its `Close`, when another panel takes
//! its place, and when the page is closed
//! ([`WorkspacesPage::forget_log`]).
//!
//! The page runs one operation at a time, which the root says
//! ([`WorkspacesPage::set_busy`]): while one runs, the New form's `Check the
//! machine`, the runtimes' items (`Show daemon log` among them: reading the
//! log is an operation), the panel's `Check again` and the steps'
//! `Try again` are disabled, the form and the menus saying why
//! ([`ONE_OPERATION_TEXT`]). While a run holds a machine and folder, `Open`
//! is disabled on the card of every Workspace whose runtime may reach the
//! same daemon ([`Busy::held`]). In an app process that does not hold the
//! app home's lock, the three items that change a machine are disabled
//! under [`RUNS_ELSEWHERE_TEXT`] when another process holds it
//! ([`Busy::runs_elsewhere`]), and under [`UNLOCKED_TEXT`] when it could not
//! be taken at all ([`Busy::unlocked`]). Why the root
//! refused an operation shows above the cards
//! ([`WorkspacesPage::operation_failed`]).
//!
//! The Tab key goes through a card in that order: `Open`, the Workspace's
//! menu button, then each runtime's menu button, in order.
//!
//! Every shell has a Workspace card at the top of its left pane
//! ([`WorkspaceCard`]), under the page while it shows; its menu opens a
//! Workspace, the page with its New form, or the page.

mod card;
mod check;
mod daemon_log;
mod form;
mod remove;
mod sign_ins_popover;
mod steps;

pub use card::{
    runtime_choice_id, workspace_choice_id, WorkspaceCard, ADD_RUNTIME_ITEM_ID, CARD_DOT_ID,
    CARD_ID, CARD_MARKER_ID, CARD_NAME_ID, CARD_RUNTIME_ID, CARD_RUNTIME_MARKER_ID,
    CARD_RUNTIME_MARK_ID, CARD_SIGN_INS_ID, NEW_WORKSPACE_ITEM_ID, RUNTIMES_ITEM_ID,
    RUNTIME_INFO_ID, WORKSPACES_ITEM_ID,
};
pub use check::{
    check_line_id, CHECK_AGAIN_ID, CHECK_ID, CHECK_RUNNING_ID, CHECK_TITLE_ID, PANEL_CLOSE_ID,
};
pub use daemon_log::{
    log_line_id, LOG_CAPTION_ID, LOG_ERROR_ID, LOG_ID, LOG_NOTE_ID, LOG_READING_ID, LOG_TITLE_ID,
};
pub use form::{
    form_isolation_id, ADD_RUNTIME_ID, CHECK_BUTTON_ID, FORM_BUSY_ID, FORM_ISOLATION_CONTAINER_ID,
    FORM_ISOLATION_ID, FORM_ISOLATION_WORKTREE_ID, RUNTIME_GROUP_ID, RUNTIME_GROUP_NOTE_ID,
    WHERE_LOCAL_REASON_ID,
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
pub use remove::{REMOVE_CANCEL_ID, REMOVE_CONFIRM_ID, REMOVE_DESCRIPTION_ID, REMOVE_TITLE_ID};
pub use sign_ins_popover::{
    SIGN_INS_POPOVER_CHECK_ALL_ID, SIGN_INS_POPOVER_ERROR_ID, SIGN_INS_POPOVER_ID,
    SIGN_INS_POPOVER_RUNTIME_ID, SIGN_INS_POPOVER_SETTINGS_ID, SIGN_INS_POPOVER_UNKNOWN_ID,
};
pub use steps::{
    step_row_id, STEPS_ENDING_ID, STEPS_ID, STEPS_LOG_ID, STEPS_NOTE_ID, STEPS_TITLE_ID,
    STEPS_WARNINGS_ID, TRY_AGAIN_ID,
};

use std::fmt;
use std::path::Path;
use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, Anchor, Bounds, Context, ElementId, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, Keystroke, ParentElement as _, Pixels, Render, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    WeakEntity, Window,
};

use crate::check_vm::{CheckState, CheckTarget, CHECK_LABEL, ONE_OPERATION_TEXT};
use crate::install_vm::{
    asked, confirm_texts, QuestionContext, StepsVm, LOG_LABEL, REINSTALL_LABEL, RESTART_LABEL,
    RUNS_ELSEWHERE_TEXT, UNLOCKED_TEXT, UPGRADE_LABEL,
};
use crate::views::pane_heading;
use crate::views::question::{self, Question};
use crate::workspace_vm::{
    back_label, remove_title, runtime_menu_label, with_folders_text, workspace_menu_label,
    FormField, RuntimeRowVm, WorkspaceRowVm, ADD_RUNTIME_ITEM, EDIT_LABEL, NEW_WORKSPACE_LABEL,
    PAGE_INTRO, PAGE_TITLE, REMOVE_LABEL, RENAME_LABEL,
};
use crate::workspaces::{sign_in_folders, Place, RuntimeId, RuntimeRef, WorkspaceId};
use check::Panel;
use daemon_log::{LogPanel, LogState};
use form::{Part, WorkspaceForm};
use remove::{confirm_remove, Removal};
use smithagents_client::remote::{Asked, DaemonLog, InstallKind};
use smithagents_core::agent::Isolation;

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
/// The questions' element ids (`views::question::Question`'s `title_id`, `description_id`, `cancel_id`, `confirm_id`).
pub const DAEMON_QUESTION_TITLE_ID: &str = "workspace-daemon-question-title";
pub const DAEMON_QUESTION_TEXT_ID: &str = "workspace-daemon-question-text";
pub const DAEMON_QUESTION_CANCEL_ID: &str = "workspace-daemon-question-cancel";
pub const DAEMON_QUESTION_CONFIRM_ID: &str = "workspace-daemon-question-confirm";
/// Element id of the steps' `Cancel`, on the row of "Copy the daemon" while
/// the copy runs and has told how far it is; drawn at no other time.
pub const CANCEL_COPY_ID: &str = "workspace-steps-cancel";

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

/// Element id of the row of the runtime whose row key is `key`
/// ([`RuntimeRowVm::key`]: its id, never reused by another runtime) of
/// Workspace `workspace`, inside its card.
pub fn runtime_row_id(workspace: &WorkspaceId, key: &str) -> ElementId {
    ElementId::Name(format!("workspace-runtime-{workspace}-{key}").into())
}

/// Element id of the button that opens the menu of the runtime whose row key
/// is `key` of Workspace `workspace`.
pub fn runtime_menu_id(workspace: &WorkspaceId, key: &str) -> ElementId {
    ElementId::Name(format!("workspace-runtime-menu-{workspace}-{key}").into())
}

/// What the owner chose on the page.
#[derive(Clone, PartialEq, Eq)]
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
    /// `isolation` is `Some(Container)` when the form's Agent isolation says
    /// Container, `None` for Worktree: only a Container choice is kept.
    Create {
        name: String,
        runtime_name: Option<String>,
        place: Place,
        isolation: Option<Isolation>,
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
    /// A runtime menu's Upgrade…, Restart daemon… or Reinstall daemon…: the root asks its question.
    Ask {
        workspace: WorkspaceId,
        runtime: RuntimeId,
        kind: InstallKind,
    },
    /// A question confirmed: its own button was pressed, for the text it
    /// showed. `asked` is what that text said, taken as the question was
    /// built ([`asked`]), which the run is asked with.
    Steps {
        workspace: WorkspaceId,
        runtime: RuntimeId,
        kind: InstallKind,
        asked: Asked,
    },
    /// The steps' `Try again`: the root asks the question of the run the
    /// steps are of again. It runs nothing by itself.
    TryAgain,
    /// The steps' `Cancel`, on the row of "Copy the daemon" while it runs:
    /// the root ends the copy, and nothing else of the run.
    CancelCopy,
    /// A runtime menu's `Show daemon log`: the root reads the log of the
    /// daemon of the runtime `runtime` of Workspace `workspace` and shows
    /// it. Nothing is asked first: it changes nothing there.
    ShowLog {
        workspace: WorkspaceId,
        runtime: RuntimeId,
    },
    /// The `Show daemon log` a failed "Start the daemon" offers on its row:
    /// the root reads the log of the daemon of the runtime the steps shown
    /// are of. The steps come back when that log's panel is closed.
    StepsLog,
    /// The question's `Remove`, asked from a runtime's menu: `runtime`
    /// leaves Workspace `workspace`.
    RemoveRuntime {
        workspace: WorkspaceId,
        runtime: RuntimeRef,
    },
    /// The Add form's `Add runtime`: a runtime named `name` (checked and
    /// trimmed; `None` when blank) at `place` (each field checked) for
    /// Workspace `workspace`, with `isolation` as [`PageEvent::Create`]'s.
    AddRuntime {
        workspace: WorkspaceId,
        name: Option<String>,
        place: Place,
        isolation: Option<Isolation>,
    },
}

/// The variant's name and the ids it holds, never a name, a place or a
/// check's target: an event is logged, and what a person typed is not.
impl fmt::Debug for PageEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PageEvent::Open(id) => f.debug_tuple("Open").field(id).finish(),
            PageEvent::Back => f.write_str("Back"),
            PageEvent::Create { .. } => f.debug_struct("Create").finish_non_exhaustive(),
            PageEvent::Rename { id, .. } => f
                .debug_struct("Rename")
                .field("id", id)
                .finish_non_exhaustive(),
            PageEvent::EditRuntime {
                workspace, runtime, ..
            } => f
                .debug_struct("EditRuntime")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .finish_non_exhaustive(),
            PageEvent::Remove(id) => f.debug_tuple("Remove").field(id).finish(),
            PageEvent::Check(CheckTarget::Listed { workspace, runtime }) => f
                .debug_struct("Check")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .finish(),
            PageEvent::Check(CheckTarget::New { .. }) => f.write_str("Check(New)"),
            PageEvent::ClosePanel => f.write_str("ClosePanel"),
            PageEvent::Ask {
                workspace,
                runtime,
                kind,
            } => f
                .debug_struct("Ask")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .field("kind", kind)
                .finish(),
            PageEvent::Steps {
                workspace,
                runtime,
                kind,
                ..
            } => f
                .debug_struct("Steps")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .field("kind", kind)
                .finish_non_exhaustive(),
            PageEvent::TryAgain => f.write_str("TryAgain"),
            PageEvent::CancelCopy => f.write_str("CancelCopy"),
            PageEvent::ShowLog { workspace, runtime } => f
                .debug_struct("ShowLog")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .finish(),
            PageEvent::StepsLog => f.write_str("StepsLog"),
            PageEvent::RemoveRuntime { workspace, runtime } => f
                .debug_struct("RemoveRuntime")
                .field("workspace", workspace)
                .field("runtime", runtime)
                .finish(),
            PageEvent::AddRuntime { workspace, .. } => f
                .debug_struct("AddRuntime")
                .field("workspace", workspace)
                .finish_non_exhaustive(),
        }
    }
}

/// What the page disables things by: whether an operation runs, the
/// Workspaces whose runtime a run holds, and whether another app process
/// holds the app home, so that this one runs nothing that changes a machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Busy {
    pub running: bool,
    pub held: Vec<WorkspaceId>,
    pub runs_elsewhere: bool,
    /// This app process could not take the app home's lock, for another
    /// reason than another process holding it, or its window was never told
    /// that it holds it: it holds none as far as it knows, so it runs
    /// nothing that changes a machine either.
    pub unlocked: bool,
    /// The listed runtime the check or the steps under way are of; `None`:
    /// none runs, or it is the New form's check.
    pub operation_of: Option<(WorkspaceId, RuntimeId)>,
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
    /// A run's steps, while they are shown, in the place of a row's check.
    steps: Option<StepsVm>,
    /// A daemon's log, while it is read or shown, in the place of a row's
    /// check and of steps. The only holder of the log's lines.
    log: Option<LogPanel>,
    /// The steps a log was read from (their own `Show daemon log`), kept
    /// aside while the log's panel is in their place, and shown again when
    /// it goes. `None` for a log read from a runtime's menu.
    steps_aside: Option<StepsVm>,
    /// The panel's own focus, which it takes as it is shown.
    panel_focus: FocusHandle,
    /// The panel, scrolled into view as it is shown.
    panel_part: Part,
    /// Why the last operation was refused, until the rows are given again
    /// or nothing runs any more.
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
            steps: None,
            log: None,
            steps_aside: None,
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
    /// focus. A row with no runtime this version uses opens nothing. For the
    /// runtime the shell shows (`row.is_shown`) the form changes the name
    /// only: its SSH fields are drawn disabled.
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
        let form =
            WorkspaceForm::edit_runtime(workspace.clone(), row, runtime, row.is_shown, window, cx);
        self.show_form(form, window, cx);
    }

    /// The Add form of Workspace `workspace`, as the cards last given hold
    /// it: "Add a runtime to <its name>", the runtime's group, `Add runtime`
    /// and `Cancel`. It takes the place of another form; the Add form of
    /// that Workspace already open stays, with what was typed, and takes the
    /// focus. A Workspace no longer listed, or one that has as many runtimes
    /// as it may, opens nothing.
    pub fn open_add_runtime(
        &mut self,
        workspace: &WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self
            .form
            .as_ref()
            .filter(|form| form.adds_to() == Some(workspace))
        {
            tracing::debug!(workspace = %workspace, "the Add form is already open");
            form.focus(window, cx);
            return;
        }
        let Some(row) = self.rows.iter().find(|row| &row.id == workspace).cloned() else {
            tracing::debug!(workspace = %workspace, "no Workspace listed to add a runtime to");
            return;
        };
        if !row.menu.add_runtime {
            tracing::debug!(workspace = %workspace, "the Workspace has as many runtimes as it may");
            return;
        }
        tracing::debug!(workspace = %workspace, "opening the Add form");
        let form = WorkspaceForm::add_runtime(&row, window, cx);
        self.show_form(form, window, cx);
    }

    /// The open form stays, with `text` under `field` until the field
    /// changes (`Buttons`: under its buttons, as [`WorkspacesPage::form_failed`]
    /// says it): the list refused what the form sent.
    pub fn form_refused(&mut self, field: FormField, text: String, cx: &mut Context<Self>) {
        match self.form.as_mut() {
            Some(form) => {
                form.refuse(field, text);
                cx.notify();
            }
            None => tracing::debug!("a refusal arrived with no form open"),
        }
    }

    fn show_form(&mut self, form: WorkspaceForm, window: &mut Window, cx: &mut Context<Self>) {
        // A form whose change waits for the root's answer is not replaced:
        // the answer is for it.
        if self.form.as_ref().is_some_and(WorkspaceForm::is_saving) {
            tracing::debug!("not opening a form: another form's change is being saved");
            return;
        }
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

    /// The question's `Remove`: the page says [`PageEvent::Remove`], or
    /// [`PageEvent::RemoveRuntime`] for a runtime's question.
    fn remove_confirmed(&mut self, removal: Removal, cx: &mut Context<Self>) {
        match removal {
            Removal::Workspace(id) => {
                tracing::debug!(workspace = %id, "remove, from the start page");
                cx.emit(PageEvent::Remove(id));
            }
            Removal::Runtime { workspace, runtime } => {
                tracing::debug!(workspace = %workspace, "remove a runtime, from the start page");
                cx.emit(PageEvent::RemoveRuntime { workspace, runtime });
            }
        }
    }

    /// What the root runs. Once nothing runs, the line that said why an
    /// operation was refused goes: it is no longer true.
    pub fn set_busy(&mut self, busy: Busy, cx: &mut Context<Self>) {
        if !busy.running {
            self.operation_error = None;
        }
        self.busy = busy;
        cx.notify();
    }

    /// The New form's list (no-op without a New form). Only a check that
    /// form asked for is shown, and only until one of its fields changes:
    /// what a check says of values no longer in the form is never shown.
    pub fn show_form_check(&mut self, state: CheckState, cx: &mut Context<Self>) {
        match self.form.as_mut().filter(|form| form.has_runtime_group()) {
            Some(form) => {
                if form.show_check(state) {
                    cx.notify();
                }
            }
            None => tracing::debug!("a check of the machine for a form no longer open"),
        }
    }

    /// A row's check, in the page's panel, above the cards; it takes the
    /// place of another panel. `name` is the runtime's shown name, which
    /// `Check again` is named with. Shown for another runtime than the
    /// panel was, it is scrolled into view as it takes the focus.
    pub fn show_check(
        &mut self,
        target: CheckTarget,
        name: String,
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
        self.steps = None;
        self.steps_aside = None;
        self.log = None;
        self.panel = Some(Panel {
            target,
            title,
            name,
            state,
        });
        cx.notify();
    }

    /// The steps, in the panel; they take the place of another panel and stay until Close.
    ///
    /// Shown where none were, or as a run begins again (steps that have not
    /// ended over ones that had), the panel is scrolled into view as it
    /// takes the focus.
    ///
    /// While a log read from the steps' own `Show daemon log` is shown, the
    /// steps kept aside for it are the ones told: steps that have ended
    /// (their "Connect" row, which follows the shell on) are kept aside as
    /// they now stand, and the log stays. Steps of a run that begins take
    /// the panel, as from any other.
    pub fn show_steps(&mut self, vm: StepsVm, cx: &mut Context<Self>) {
        if self.log.is_some() && self.steps_aside.is_some() && vm.ended {
            self.steps_aside = Some(vm);
            return;
        }
        self.steps_aside = None;
        let new = self
            .steps
            .as_ref()
            .is_none_or(|shown| shown.ended && !vm.ended);
        if new {
            // As a form just shown is: the first part the focus enters.
            self.reveal_shown_form = true;
        }
        self.panel = None;
        self.log = None;
        self.steps = Some(vm);
        cx.notify();
    }

    /// The log of a runtime's daemon is being read, since `since` on GPUI's
    /// clock: the panel, titled `title`, says so with the time passed. It
    /// takes the place of another panel, and is scrolled into view as it
    /// takes the focus.
    ///
    /// `from_steps`: the read was asked from the steps' own `Show daemon
    /// log`. The steps shown are then kept aside, and come back when the
    /// log's panel goes ([`WorkspacesPage::close_panel`]), whatever the read
    /// answered. A read asked from a runtime's menu keeps nothing aside.
    pub fn show_log_reading(
        &mut self,
        title: String,
        since: Instant,
        from_steps: bool,
        cx: &mut Context<Self>,
    ) {
        // As a form just shown is: the first part the focus enters.
        self.reveal_shown_form = true;
        self.panel = None;
        self.steps_aside = self.steps.take().filter(|_| from_steps);
        self.log = Some(LogPanel::new(title, LogState::Reading { since }, cx));
        cx.notify();
    }

    /// A daemon's log, in the panel, titled `title`: its caption, the note
    /// and its lines, or, in their place, why it could not be read. It
    /// takes the place of another panel and stays until Close, or until the
    /// page is closed ([`WorkspacesPage::forget_log`]).
    ///
    /// The lines are held here and nowhere else, and are never logged.
    pub fn show_log(
        &mut self,
        title: String,
        log: Result<DaemonLog, String>,
        cx: &mut Context<Self>,
    ) {
        if self.log.is_none() {
            // As a form just shown is: the first part the focus enters.
            self.reveal_shown_form = true;
        }
        let state = match log {
            Ok(log) => LogState::Read(log),
            Err(text) => LogState::Failed(text),
        };
        self.panel = None;
        self.steps = None;
        self.log = Some(LogPanel::new(title, state, cx));
        cx.notify();
    }

    /// The page is closed, or a read ended while it was: a log's panel that
    /// holds lines, or that still says the log is read when `ended` (its
    /// read has ended, and what it read is not kept), goes, and its lines
    /// with it. A panel that says why a read failed holds no line, and
    /// stays; so does one whose read goes on.
    pub fn forget_log(&mut self, ended: bool, cx: &mut Context<Self>) {
        let goes = self
            .log
            .as_ref()
            .is_some_and(|log| log.holds_lines() || (ended && log.reading()));
        if goes {
            tracing::debug!("a daemon's log leaves the start page: its lines are not kept");
            self.log = None;
            // The steps it was read from are shown again in its place.
            self.steps = self.steps_aside.take();
            cx.notify();
        }
    }

    /// A key pressed on the log's lines: whether it scrolled them.
    fn log_key(&self, keystroke: &Keystroke) -> bool {
        self.log
            .as_ref()
            .is_some_and(|log| log.scroll_by_key(keystroke))
    }

    /// Asks `confirm_texts(kind, .., context)`'s question for the runtime `runtime` of Workspace
    /// `workspace` as the cards last given hold it (`views::question::ask`: Cancel focused, Enter
    /// is Cancel, the confirm button the only way on), then says PageEvent::Steps with
    /// `asked(kind, &context)`. A runtime no longer listed asks nothing.
    ///
    /// The question's title, text and button are [`confirm_texts`]' and
    /// nothing else, and what [`PageEvent::Steps`] carries is [`asked`] of
    /// the same `context`, taken here, as the question is built: what a run
    /// is asked with is what its question said. The event is said once the
    /// question has closed, and the panel then takes the focus. Nothing but
    /// the question's own button says it. A runtime on this computer asks
    /// nothing either.
    pub fn ask_steps(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        kind: InstallKind,
        context: QuestionContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let listed = self
            .rows
            .iter()
            .filter(|row| &row.id == workspace)
            .flat_map(|row| &row.runtimes)
            .find_map(|row| {
                let listed = row.runtime.as_ref().filter(|it| &it.id == runtime)?;
                match &listed.place {
                    Place::Ssh(ssh) => Some((row.shown.clone(), ssh.clone())),
                    Place::ThisComputer => None,
                }
            });
        let Some((name, ssh)) = listed else {
            tracing::debug!(workspace = %workspace, "no runtime on another machine to ask about");
            return;
        };
        tracing::debug!(workspace = %workspace, ?kind, "asking before a runtime's daemon is changed");
        let (title, text, button) = confirm_texts(kind, &name, &ssh, &context);
        let said = asked(kind, &context);
        let page = cx.entity().downgrade();
        let (workspace, runtime) = (workspace.clone(), runtime.clone());
        question::ask(
            Question {
                title_id: DAEMON_QUESTION_TITLE_ID,
                title: SharedString::from(title),
                description_id: DAEMON_QUESTION_TEXT_ID,
                description: SharedString::from(text),
                cancel_id: DAEMON_QUESTION_CANCEL_ID,
                confirm_id: DAEMON_QUESTION_CONFIRM_ID,
                confirm: SharedString::from(button),
                confirm_ignores_enter: false,
            },
            move |window, cx| {
                let event = PageEvent::Steps {
                    workspace: workspace.clone(),
                    runtime: runtime.clone(),
                    kind,
                    asked: said,
                };
                let page = page.clone();
                // Once the question has closed: what the root then shows,
                // or asks, comes after it.
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |_, cx| {
                        tracing::debug!(?kind, "a question was confirmed, on the start page");
                        cx.emit(event);
                    });
                    // After the root has shown the steps, which the page's
                    // event reaches first; never over a question the root
                    // asked instead, whose Cancel keeps the focus.
                    window.defer(cx, move |window, cx| {
                        if window.has_active_dialog(cx) {
                            return;
                        }
                        let _ = page.update(cx, |page, cx| page.focus_panel(window, cx));
                    });
                });
            },
            window,
            cx,
        );
    }

    /// Takes the panel away. When the focus was in it, the root gives it to
    /// the page (its focus-lost guard).
    ///
    /// A log read from the steps' `Show daemon log` goes, its lines with
    /// it, and the steps kept aside for it are shown again, as they stand
    /// now: the failed row's sentence, the ending and `Try again` are not
    /// lost to a look at the log. Whether steps are shown after it.
    pub fn close_panel(&mut self, cx: &mut Context<Self>) -> bool {
        let steps = self.steps.take().is_some();
        // A log's lines go with its panel.
        let steps = self.log.take().is_some() || steps;
        if self.panel.take().is_some() || steps {
            tracing::debug!("closing the start page's panel");
            cx.notify();
        }
        self.steps = self.steps_aside.take();
        self.steps.is_some()
    }

    /// A line above the cards: why the last operation was refused; it goes
    /// with the next list, or once nothing runs any more.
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

    /// An item of a runtime's menu that changes its daemon: the page says
    /// [`PageEvent::Ask`], and asks nothing itself.
    fn ask(
        &mut self,
        workspace: WorkspaceId,
        runtime: RuntimeId,
        kind: InstallKind,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(workspace = %workspace, ?kind, "a runtime's daemon, from the start page");
        cx.emit(PageEvent::Ask {
            workspace,
            runtime,
            kind,
        });
    }

    /// The panel takes the focus, when it is shown.
    fn focus_panel(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.is_some() || self.steps.is_some() || self.log.is_some() {
            self.panel_focus.focus(window, cx);
        }
    }

    /// A runtime menu's `Show daemon log`: the page says
    /// [`PageEvent::ShowLog`], and reads nothing itself.
    fn ask_log(&mut self, workspace: WorkspaceId, runtime: RuntimeId, cx: &mut Context<Self>) {
        tracing::debug!(workspace = %workspace, "a runtime's daemon log, from the start page");
        cx.emit(PageEvent::ShowLog { workspace, runtime });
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
        // While a run holds the machine and folder its runtime may reach:
        // `Back to it`, on the open one, opens nothing and stays.
        let held = !row.is_open && self.busy.held.contains(&row.id);
        let open = row.open_label.map(|label| {
            let id = row.id.clone();
            Button::new(workspace_open_id(&row.id))
                .label(label)
                // Named with its Workspace: "Open" alone is on every card.
                .accessibility_label(format!("{label} {}", row.name))
                .small()
                .disabled(held)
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
        let items = runtime.menu;
        let menu = (items.edit || items.remove.is_some())
            .then(|| runtime_menu_button(row, runtime, foreground, &self.busy, cx));
        h_flex()
            .id(runtime_row_id(&row.id, &runtime.key))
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
    // At the card's right end: the menu opens to the left.
    crate::views::overlay::dropdown_menu_with_anchor(
        Button::new(workspace_menu_id(&row.id))
            .icon(Icon::new(IconName::Ellipsis).text_color(foreground))
            .ghost()
            .small()
            .accessibility_label(workspace_menu_label(&row.name)),
        Anchor::TopRight,
        move |menu, _, _| workspace_menu_items(menu, &row, &page),
    )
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
    // Directly above the item it is about.
    if let Some(reason) = row.menu.add_reason {
        menu = menu.label(reason);
    }
    let (add_page, add_id) = (page.clone(), row.id.clone());
    menu = menu.item(
        PopupMenuItem::new(ADD_RUNTIME_ITEM)
            .disabled(!row.menu.add_runtime)
            .on_click(move |_, window, cx| {
                let (page, id) = (add_page.clone(), add_id.clone());
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |page, cx| page.open_add_runtime(&id, window, cx));
                });
            }),
    );
    if let Some(enabled) = row.menu.remove {
        let (page, id, name) = (page.clone(), row.id.clone(), row.name.clone());
        let (text, folder) = (row.remove_text.clone(), row.local_folder.clone());
        menu = menu.item(
            PopupMenuItem::new(REMOVE_LABEL)
                .disabled(!enabled)
                .on_click(move |_, window, cx| {
                    let (page, id, name, text, folder) = (
                        page.clone(),
                        id.clone(),
                        name.clone(),
                        text.clone(),
                        folder.clone(),
                    );
                    window.defer(cx, move |window, cx| {
                        let text = with_sign_in_folders(text, folder.as_deref());
                        confirm_remove(
                            page,
                            Removal::Workspace(id),
                            remove_title(&name),
                            text,
                            window,
                            cx,
                        )
                    });
                }),
        );
    }
    menu
}

/// The button that opens the menu of `runtime`, of `row`'s Workspace, whose
/// `Edit…` opens the runtime's Edit form after the menu has closed;
/// `busy` what the root runs, and whether this app process holds the app
/// home's lock.
fn runtime_menu_button(
    row: &WorkspaceRowVm,
    runtime: &RuntimeRowVm,
    foreground: Hsla,
    busy: &Busy,
    cx: &Context<WorkspacesPage>,
) -> impl IntoElement {
    let page = cx.entity().downgrade();
    let (workspace, runtime) = (row.id.clone(), runtime.clone());
    let busy = busy.clone();
    // At the row's right end: the menu opens to the left.
    crate::views::overlay::dropdown_menu_with_anchor(
        Button::new(runtime_menu_id(&workspace, &runtime.key))
            .icon(Icon::new(IconName::Ellipsis).text_color(foreground))
            .ghost()
            .small()
            .accessibility_label(runtime_menu_label(&runtime.shown, &row.name)),
        Anchor::TopRight,
        move |menu, _, _| runtime_menu_items(menu, &workspace, &runtime, &busy, &page),
    )
}

/// `runtime`'s menu: the line that says why its item is disabled, when it
/// is, then `Edit…` and `Remove…` as [`RuntimeRowVm::menu`] has them
/// (`Remove…` also disabled while the check or the steps under way are of
/// this very runtime, under the line the daemon's items have; its question
/// is [`confirm_remove`]'s). For a runtime on
/// another machine, after a separator: while an operation runs
/// (`busy.running`) the line [`ONE_OPERATION_TEXT`], then `Check the machine`, disabled under
/// it, which shows the check in the panel and gives it the focus once the
/// menu has closed; then `Upgrade…`, `Restart daemon…` and `Reinstall
/// daemon…`, each of which says [`PageEvent::Ask`] once the menu has
/// closed, disabled while an operation runs, and, in an app process that
/// does not hold the app home's lock, disabled under a line that follows
/// `Check the machine`: [`RUNS_ELSEWHERE_TEXT`] when another process holds
/// it, [`UNLOCKED_TEXT`] when it could not be taken at all. Last, `Show
/// daemon log`, which says [`PageEvent::ShowLog`] once the menu has closed
/// and gives the panel the focus: disabled while an operation runs, and
/// for no other reason.
fn runtime_menu_items(
    mut menu: PopupMenu,
    workspace: &WorkspaceId,
    runtime: &RuntimeRowVm,
    busy: &Busy,
    page: &WeakEntity<WorkspacesPage>,
) -> PopupMenu {
    let running = busy.running;
    let items = runtime.menu;
    if let Some(reason) = items.reason {
        menu = menu.label(reason);
    }
    let checked = runtime.runtime.as_ref().map(|it| {
        let target = CheckTarget::Listed {
            workspace: workspace.clone(),
            runtime: it.id.clone(),
        };
        (target, it.id.clone())
    });
    menu = edit_and_remove_items(menu, workspace, runtime, busy, page);
    let check_page = page.clone();
    let asks = (page.clone(), workspace.clone());
    let Some((target, id)) = checked.filter(|_| items.daemon) else {
        return menu;
    };
    menu = menu.separator();
    if running {
        menu = menu.label(ONE_OPERATION_TEXT);
    }
    menu = menu.item(PopupMenuItem::new(CHECK_LABEL).disabled(running).on_click(
        move |_, window, cx| {
            let (page, target) = (check_page.clone(), target.clone());
            window.defer(cx, move |window, cx| {
                let _ = page.update(cx, |page, cx| page.ask_check(target, cx));
                // After the root has shown the panel, which the page's
                // event reaches first.
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |page, cx| page.focus_panel(window, cx));
                });
            });
        },
    ));
    let no_lock = match (busy.runs_elsewhere, busy.unlocked) {
        (true, _) => Some(RUNS_ELSEWHERE_TEXT),
        (false, true) => Some(UNLOCKED_TEXT),
        (false, false) => None,
    };
    if let Some(why) = no_lock {
        menu = menu.label(why);
    }
    let (page, workspace) = asks;
    for (label, kind) in [
        (UPGRADE_LABEL, InstallKind::Upgrade),
        (RESTART_LABEL, InstallKind::Restart),
        (REINSTALL_LABEL, InstallKind::Reinstall),
    ] {
        let (page, workspace, id) = (page.clone(), workspace.clone(), id.clone());
        menu = menu.item(
            PopupMenuItem::new(label)
                .disabled(running || no_lock.is_some())
                .on_click(move |_, window, cx| {
                    let (page, workspace, id) = (page.clone(), workspace.clone(), id.clone());
                    // Once the menu has closed and handed the focus back:
                    // the question keeps the focus it takes.
                    window.defer(cx, move |_, cx| {
                        let _ = page.update(cx, |page, cx| page.ask(workspace, id, kind, cx));
                    });
                }),
        );
    }
    // The last item. It changes nothing on the machine, so it asks nothing
    // and needs no lock: it is disabled only while an operation runs.
    menu = menu.item(PopupMenuItem::new(LOG_LABEL).disabled(running).on_click(
        move |_, window, cx| {
            let (page, workspace, id) = (page.clone(), workspace.clone(), id.clone());
            window.defer(cx, move |window, cx| {
                let _ = page.update(cx, |page, cx| page.ask_log(workspace, id, cx));
                // After the root has shown the panel, which the page's
                // event reaches first.
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |page, cx| page.focus_panel(window, cx));
                });
            });
        },
    ));
    menu
}

/// `runtime`'s `Edit…` and `Remove…`, of [`runtime_menu_items`], as
/// [`RuntimeRowVm::menu`] has them; `Remove…` is also disabled while the
/// check or the steps under way are of this very runtime.
fn edit_and_remove_items(
    mut menu: PopupMenu,
    workspace: &WorkspaceId,
    runtime: &RuntimeRowVm,
    busy: &Busy,
    page: &WeakEntity<WorkspacesPage>,
) -> PopupMenu {
    let items = runtime.menu;
    if items.edit {
        let (page, workspace, edited) = (page.clone(), workspace.clone(), runtime.clone());
        menu = menu.item(
            PopupMenuItem::new(EDIT_LABEL).on_click(move |_, window, cx| {
                let (page, workspace, runtime) = (page.clone(), workspace.clone(), edited.clone());
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |page, cx| {
                        page.open_edit_runtime(&workspace, &runtime, window, cx)
                    });
                });
            }),
        );
    }
    if let Some(enabled) = items.remove {
        // Also while the check or the steps under way are of this very
        // runtime: the daemon's items say why, under their line.
        let operating = runtime.runtime.as_ref().is_some_and(|it| {
            busy.operation_of
                .as_ref()
                .is_some_and(|(of, id)| of == workspace && *id == it.id)
        });
        let (page, workspace, runtime) = (page.clone(), workspace.clone(), runtime.clone());
        menu = menu.item(
            PopupMenuItem::new(REMOVE_LABEL)
                .disabled(!enabled || operating)
                .on_click(move |_, window, cx| {
                    let (page, workspace, runtime) =
                        (page.clone(), workspace.clone(), runtime.clone());
                    window.defer(cx, move |window, cx| {
                        let title = runtime.remove_title.clone();
                        let text = with_sign_in_folders(
                            runtime.remove_text.clone(),
                            runtime.local_folder.as_deref(),
                        );
                        let removal = Removal::Runtime {
                            workspace,
                            runtime: runtime.target.clone(),
                        };
                        confirm_remove(page, removal, title, text, window, cx)
                    });
                }),
        );
    }
    menu
}

/// `text`, the question before a remove, and what stays signed in the
/// folder of a runtime on this computer: its sign-in folders are looked for
/// now, when the question opens, and never while rows are drawn.
fn with_sign_in_folders(text: String, folder: Option<&Path>) -> String {
    match folder {
        Some(folder) => with_folders_text(text, sign_in_folders(folder), cfg!(target_os = "macos")),
        None => text,
    }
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
        let steps = self.steps.as_ref().map(|vm| {
            self.panel_part
                .wrap(steps::steps_panel(vm, &self.panel_focus, running, now, cx))
        });
        let log = self.log.as_ref().map(|log| {
            self.panel_part
                .wrap(log.render(&self.panel_focus, now, window, cx))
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
                    .children(steps)
                    .children(log)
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
