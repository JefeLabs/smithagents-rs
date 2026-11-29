//! The start page: the list of Workspaces, inside the main window
//! ([`WorkspacesPage`]). The window's root view
//! ([`AppRoot`](crate::app_root::AppRoot)) owns it and draws it over the
//! shell, below the title bar, while it is shown.
//!
//! The page only says what was chosen ([`PageEvent`]); the root acts on it,
//! outside any update of the shell, since opening a Workspace drops the
//! shell.
//!
//! From the top: `Back to <name>` (the open Workspace's), the heading, the
//! sentence that says what a Workspace is, the notice of a list whose
//! changes are not saved (when there is one), then one row per Workspace:
//! its name, where it runs, and `Open` (`Back to it` on the open one, no
//! button on an entry of a newer kind).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, ElementId, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use crate::views::pane_heading;
use crate::workspace_vm::{back_label, WorkspaceRowVm, PAGE_INTRO, PAGE_TITLE};
use crate::workspaces::WorkspaceId;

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
/// Element id of the notice of a list whose changes are not saved (a
/// status; absent when there is none).
pub const NOTICE_ID: &str = "workspaces-notice";
/// Element id of the list of rows.
pub const LIST_ID: &str = "workspaces-list";
/// Element id of a row's name, inside the row ([`workspace_row_id`]).
pub const ROW_NAME_ID: &str = "workspace-row-name";
/// Element id of a row's runtime line, inside the row.
pub const ROW_LINE_ID: &str = "workspace-row-line";

/// Element id of Workspace `id`'s row.
pub fn workspace_row_id(id: &WorkspaceId) -> ElementId {
    ElementId::Name(format!("workspace-row-{id}").into())
}

/// Element id of Workspace `id`'s `Open` (or `Back to it`) button.
pub fn workspace_open_id(id: &WorkspaceId) -> ElementId {
    ElementId::Name(format!("workspace-open-{id}").into())
}

/// What the owner chose on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEvent {
    /// A row's `Open`, or `Back to it` on the open Workspace.
    Open(WorkspaceId),
    /// `Back to <name>`.
    Back,
}

/// The start page. It shows what it was last given ([`WorkspacesPage::set_list`]).
pub struct WorkspacesPage {
    focus: FocusHandle,
    rows: Vec<WorkspaceRowVm>,
    /// The open Workspace's name, for the way back.
    open_name: String,
    /// The notice of a list whose changes are not saved.
    notice: Option<String>,
}

impl WorkspacesPage {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            rows: Vec::new(),
            open_name: String::new(),
            notice: None,
        }
    }

    /// The rows, and the open Workspace's name for its Back button.
    pub fn set_list(
        &mut self,
        rows: Vec<WorkspaceRowVm>,
        open_name: String,
        cx: &mut Context<Self>,
    ) {
        self.rows = rows;
        self.open_name = open_name;
        cx.notify();
    }

    /// Says `notice` once, above the rows, while the list's changes are not
    /// saved; `None` says nothing.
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
                        Label::new(row.line.clone())
                            .id(ROW_LINE_ID)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .truncate(),
                    ),
            )
            .children(open)
    }
}

impl Focusable for WorkspacesPage {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<PageEvent> for WorkspacesPage {}

impl Render for WorkspacesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let rows: Vec<_> = self.rows.iter().map(|row| self.row(row, cx)).collect();
        v_flex()
            .id(PAGE_ID)
            .test_support()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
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
                        v_flex()
                            .gap_1()
                            .child(pane_heading(HEADING_ID, PAGE_TITLE, foreground))
                            .child(
                                Label::new(PAGE_INTRO)
                                    .id(INTRO_ID)
                                    .text_sm()
                                    .text_color(muted),
                            ),
                    )
                    .children(notice)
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
