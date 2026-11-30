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
//! say: it was set aside, or its changes are not saved); the New or Edit form while one is open; why the last remove
//! failed (when it did); then one row per Workspace: its name, its
//! runtime's line, `Open` (`Back to it` on the open one, no button on an
//! entry of a newer kind), and its menu ([`row_menu`](crate::workspace_vm::row_menu)):
//! `Edit…`, which opens the Edit form, and `Remove…`, which asks first
//! ([`remove`]): what stays of a Workspace on this computer is its folder,
//! of one on another machine its daemon and its home there.
//!
//! Every shell has a Workspace card at the top of its left pane
//! ([`WorkspaceCard`]), under the page while it shows; its menu opens a
//! Workspace, the page with its New form, or the page.

mod card;
mod form;
mod remove;

pub use card::{
    workspace_choice_id, WorkspaceCard, CARD_DOT_ID, CARD_ID, CARD_MARKER_ID, CARD_NAME_ID,
    CARD_RUNTIME_ID, CARD_RUNTIME_MARK_ID, NEW_WORKSPACE_ITEM_ID, RUNTIME_INFO_ID,
    WORKSPACES_ITEM_ID,
};
pub use form::{
    CloseForm, ADDRESS_ERROR_ID, ADDRESS_INPUT_ID, CANCEL_FORM_ID, CONNECTION_FORWARD_ID,
    CONNECTION_HTTPS_ID, CONNECTION_ID, CREATE_ID, DESTINATION_ERROR_ID, DESTINATION_HELP_ID,
    DESTINATION_INPUT_ID, FORM_ERROR_ID, FORM_ID, FORM_KEY_CONTEXT, FORM_TITLE_ID, FORWARD_HELP_ID,
    HOME_ERROR_ID, HOME_HELP_ID, HOME_INPUT_ID, HTTPS_HELP_ID, HTTPS_PORT_ERROR_ID,
    HTTPS_PORT_INPUT_ID, LISTEN_ERROR_ID, LISTEN_INPUT_ID, NAME_ERROR_ID, NAME_INPUT_ID, SAVE_ID,
    SSH_PORT_ERROR_ID, SSH_PORT_INPUT_ID, WHERE_ID, WHERE_LOCAL_ID, WHERE_SSH_ID,
};
pub use remove::{REMOVE_CANCEL_ID, REMOVE_CONFIRM_ID, REMOVE_DESCRIPTION_ID, REMOVE_TITLE_ID};

use std::path::PathBuf;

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

use crate::views::pane_heading;
use crate::workspace_vm::{
    back_label, remove_local_text, remove_ssh_text, WorkspaceRowVm, EDIT_LABEL, NEWER_REMOVE_TEXT,
    NEW_WORKSPACE_LABEL, PAGE_INTRO, PAGE_TITLE, REMOVE_LABEL,
};
use crate::workspaces::{workspace_folder, Place, WorkspaceId};
use form::WorkspaceForm;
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
/// Element id of the list of rows.
pub const LIST_ID: &str = "workspaces-list";
/// Element id of a row's name, inside the row ([`workspace_row_id`]).
pub const ROW_NAME_ID: &str = "workspace-row-name";
/// Element id of a row's runtime line, inside the row.
pub const ROW_LINE_ID: &str = "workspace-row-line";
/// Element id of `New Workspace`, which opens the New form.
pub const NEW_WORKSPACE_ID: &str = "new-workspace";

/// Element id of Workspace `id`'s row.
pub fn workspace_row_id(id: &WorkspaceId) -> ElementId {
    ElementId::Name(format!("workspace-row-{id}").into())
}

/// Element id of Workspace `id`'s `Open` (or `Back to it`) button.
pub fn workspace_open_id(id: &WorkspaceId) -> ElementId {
    ElementId::Name(format!("workspace-open-{id}").into())
}

/// Element id of the button that opens Workspace `id`'s row menu.
pub fn workspace_menu_id(id: &WorkspaceId) -> ElementId {
    ElementId::Name(format!("workspace-menu-{id}").into())
}

/// What the owner chose on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEvent {
    /// A row's `Open`, or `Back to it` on the open Workspace.
    Open(WorkspaceId),
    /// `Back to <name>`.
    Back,
    /// The New form's `Create Workspace`, with a name already checked and
    /// trimmed ([`crate::workspace_vm::validate_name`]) and the place of the
    /// runtime its fields make, each checked.
    Create { name: String, runtime: Place },
    /// The Edit form's `Save`, with a name and a place checked as Create's;
    /// the place is of the kind the Workspace's first runtime has.
    Edit {
        id: WorkspaceId,
        name: String,
        runtime: Place,
    },
    /// The question's `Remove`: Workspace `id` leaves the list.
    Remove(WorkspaceId),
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
    /// The app home, for the folder the question before a remove names.
    app_home: PathBuf,
    rows: Vec<WorkspaceRowVm>,
    /// The open Workspace's name, for the way back.
    open_name: String,
    /// What loading the list at launch found.
    notice: Option<String>,
    /// The New or the Edit form, while one is open.
    form: Option<WorkspaceForm>,
    /// A form was just shown: the first part the focus enters is scrolled
    /// into view once, whatever moved the focus there (an Edit chosen with
    /// the pointer from a row far down opens the form out of view).
    reveal_shown_form: bool,
    /// Why the last remove failed, until the rows are given again.
    remove_error: Option<String>,
}

impl WorkspacesPage {
    /// The page of the Workspaces of `app_home`; the root gives it its rows.
    pub fn new(app_home: PathBuf, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            window_active: (false, false),
            app_home,
            rows: Vec::new(),
            open_name: String::new(),
            notice: None,
            form: None,
            reveal_shown_form: false,
            remove_error: None,
        }
    }

    /// The New form: an empty name, focused. It takes the place of an Edit
    /// form; a New form already open stays, with what was typed in it, and
    /// takes the focus (the card's "New Workspace…" while it is open).
    pub fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_ref().filter(|form| form.edits().is_none()) {
            tracing::debug!("the New Workspace form is already open");
            form.focus(window, cx);
            return;
        }
        tracing::debug!("opening the New Workspace form");
        let form = WorkspaceForm::new(window, cx);
        self.show_form(form, window, cx);
    }

    /// The Edit form of Workspace `id`, which runs where `runtime` says: the
    /// title "Edit <title_name>", the name field filled in with `value` and
    /// focused, its runtime as a line, the SSH fields filled in for
    /// another machine, "Save" and "Cancel". `title_name` is the
    /// Workspace's name as its row shows it (its id when nothing of the
    /// name is left); `value` is the name as shown, empty then. It takes the
    /// place of another form already open; the Edit form of `id` already
    /// open stays, with what was typed in it, and takes the focus.
    pub fn open_edit(
        &mut self,
        id: &WorkspaceId,
        title_name: &str,
        value: &str,
        runtime: &Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self.form.as_ref().filter(|form| form.edits() == Some(id)) {
            tracing::debug!(workspace = %id, "the Edit form is already open");
            form.focus(window, cx);
            return;
        }
        tracing::debug!(workspace = %id, "opening the Edit form");
        let form = WorkspaceForm::edit(id.clone(), title_name, value, runtime, window, cx);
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
            None => tracing::debug!("a create or a rename failed with no form open"),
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

    /// Gives the focus to the open form's name field while a form is open,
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

    /// The rows, and the open Workspace's name for its Back button. What
    /// was said of a failed remove goes, and so does the Edit form of a
    /// Workspace no longer listed.
    pub fn set_list(
        &mut self,
        rows: Vec<WorkspaceRowVm>,
        open_name: String,
        cx: &mut Context<Self>,
    ) {
        let edited = self.form.as_ref().and_then(WorkspaceForm::edits);
        if edited.is_some_and(|id| !rows.iter().any(|row| &row.id == id)) {
            tracing::debug!("the Workspace being edited is no longer listed");
            self.form = None;
        }
        self.rows = rows;
        self.open_name = open_name;
        self.remove_error = None;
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

    fn row(&self, row: &WorkspaceRowVm, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let open = row.open_label.map(|label| {
            let id = row.id.clone();
            Button::new(workspace_open_id(&row.id))
                .label(label)
                .small()
                .when(row.is_open, |button| button.outline())
                .when(!row.is_open, |button| button.primary())
                .on_click(cx.listener(move |_, _, _, cx| {
                    tracing::debug!(workspace = %id, "open, from the start page");
                    cx.emit(PageEvent::Open(id.clone()));
                }))
        });
        h_flex()
            .id(workspace_row_id(&row.id))
            .role(Role::ListItem)
            .test_support()
            .aria_label(row.name.clone())
            .w_full()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        Label::new(row.name.clone())
                            .id(ROW_NAME_ID)
                            .text_sm()
                            .truncate(),
                    )
                    .child(
                        Label::new(row.shown_line())
                            .id(ROW_LINE_ID)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate(),
                    ),
            )
            .children(open)
            .child(self.row_menu_button(row, theme.foreground, cx))
    }

    /// The button that opens `row`'s menu, which opens the Edit form or the
    /// question before a remove. Both open after the menu has closed and
    /// handed the focus back, so they keep the focus they take.
    fn row_menu_button(
        &self,
        row: &WorkspaceRowVm,
        foreground: Hsla,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let page = cx.entity().downgrade();
        let row = row.clone();
        let remove_text = match &row.runtime {
            Some(Place::ThisComputer) => {
                remove_local_text(&workspace_folder(&self.app_home, &row.id))
            }
            Some(Place::Ssh(ssh)) => remove_ssh_text(ssh),
            None => NEWER_REMOVE_TEXT.to_owned(),
        };
        Button::new(workspace_menu_id(&row.id))
            .icon(Icon::new(IconName::Ellipsis).text_color(foreground))
            .ghost()
            .small()
            .accessibility_label(format!("{} menu", row.name))
            // At the row's right end: the menu opens to the left.
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                row_menu_items(menu, &row, &remove_text, &page)
            })
    }
}

/// `row`'s menu: the line that says why its items are disabled, when they
/// are, then `Edit…` and `Remove…` as [`WorkspaceRowVm::menu`] has them.
/// `remove_text` is what the question says stays on disk.
fn row_menu_items(
    mut menu: PopupMenu,
    row: &WorkspaceRowVm,
    remove_text: &str,
    page: &WeakEntity<WorkspacesPage>,
) -> PopupMenu {
    if let Some(reason) = row.menu.reason {
        menu = menu.label(reason);
    }
    // Only an entry this version opens has a runtime, and an `Edit…`.
    if let (Some(enabled), Some(runtime)) = (row.menu.edit, row.runtime.clone()) {
        let (page, id) = (page.clone(), row.id.clone());
        let (name, value) = (row.name.clone(), row.edit_name.clone());
        menu = menu.item(PopupMenuItem::new(EDIT_LABEL).disabled(!enabled).on_click(
            move |_, window, cx| {
                let (page, id, runtime) = (page.clone(), id.clone(), runtime.clone());
                let (name, value) = (name.clone(), value.clone());
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |page, cx| {
                        page.open_edit(&id, &name, &value, &runtime, window, cx)
                    });
                });
            },
        ));
    }
    if let Some(enabled) = row.menu.remove {
        let (page, id, name) = (page.clone(), row.id.clone(), row.name.clone());
        let text = remove_text.to_owned();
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
        let rows: Vec<_> = self.rows.iter().map(|row| self.row(row, cx)).collect();
        let form = self.form.as_ref().map(|form| form.render(cx));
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
                    .children(remove_error)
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
