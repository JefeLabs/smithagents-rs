//! What "Check the machine" shows, in the New form or in the page's panel
//! ([`WorkspacesPage::show_check`]).
//!
//! While it runs, one line says what it does and the time passed
//! ([`CHECK_RUNNING_ID`], [`check_running_text`]), read from GPUI's clock
//! each time it is drawn. Then its sections, each a title (a heading) over
//! a list of its lines named by that title, each line marked Fine, Warning
//! or Blocker by an icon of its own shape and named so ([`line_label`]): a
//! state is never told by colour alone.
//!
//! It draws what it was given: the sections were computed once, when the
//! check ended. Nothing here reads what the machine answered or a file of
//! this computer.
//!
//! The panel, above the cards: the check's title
//! ([`check_title`](crate::check_vm::check_title)), the list, `Check again`
//! (disabled while any operation runs) and, once the check has ended,
//! `Close`. Its own focus, which it takes as it is shown, is just before
//! `Check again` in the Tab order.

use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit::{
    div, App, Context, ElementId, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::{PageEvent, WorkspacesPage};
use crate::check_vm::{
    check_again_label, check_running_text, line_label, CheckSectionVm, CheckState, CheckTarget,
    Severity, CHECK_AGAIN_LABEL, CHECK_LABEL,
};
use crate::views::pane_heading;

/// Element id of the check's list, in the New form or in the panel: while
/// the check runs it holds [`CHECK_RUNNING_ID`], then its sections.
pub const CHECK_ID: &str = "workspace-check";
/// Element id of the panel's `Check again`.
pub const CHECK_AGAIN_ID: &str = "workspace-check-again";
/// Element id of the panel's title.
pub const CHECK_TITLE_ID: &str = "workspace-check-title";
/// Element id of the line that says what the check does and the time
/// passed, while it runs.
pub const CHECK_RUNNING_ID: &str = "workspace-check-running";
/// Element id of the panel's `Close`, drawn once its operation has ended.
pub const PANEL_CLOSE_ID: &str = "workspace-panel-close";
/// Element id of the panel.
const PANEL_ID: &str = "workspace-panel";

/// The panel's button that takes it away.
const CLOSE_LABEL: &str = "Close";

/// Line `line` of section `section` (both from 0): "workspace-check-<section>-<line>".
pub fn check_line_id(section: usize, line: usize) -> ElementId {
    ElementId::Name(format!("workspace-check-{section}-{line}").into())
}

/// A row's check, shown in the page's panel.
pub(super) struct Panel {
    pub(super) target: CheckTarget,
    /// [`check_title`](crate::check_vm::check_title) of the runtime's shown name.
    pub(super) title: String,
    /// The runtime's shown name, which `Check again` is named with.
    pub(super) name: String,
    pub(super) state: CheckState,
}

impl Panel {
    /// The panel, `focus` its own, `running` whether any operation runs
    /// (`Check again` is then disabled), `now` GPUI's clock.
    pub(super) fn render(
        &self,
        focus: &FocusHandle,
        running: bool,
        now: Instant,
        cx: &Context<WorkspacesPage>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let (border, foreground) = (theme.border, theme.foreground);
        let ended = matches!(self.state, CheckState::Done(_));
        let target = self.target.clone();
        let close = ended.then(|| {
            Button::new(PANEL_CLOSE_ID)
                .label(CLOSE_LABEL)
                .accessibility_label(format!("{CLOSE_LABEL}: {}", self.title))
                .outline()
                .small()
                .on_click(cx.listener(|_, _, _, cx| {
                    tracing::debug!("the panel's Close, on the start page");
                    cx.emit(PageEvent::ClosePanel);
                }))
        });
        v_flex()
            .id(PANEL_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(self.title.clone())
            .track_focus(focus)
            .w_full()
            .gap_3()
            .p_4()
            .rounded_md()
            .border_1()
            .border_color(border)
            .child(pane_heading(CHECK_TITLE_ID, self.title.clone(), foreground))
            .child(check_list(&self.state, now, cx))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new(CHECK_AGAIN_ID)
                            .label(CHECK_AGAIN_LABEL)
                            .accessibility_label(check_again_label(&self.name))
                            .outline()
                            .small()
                            .disabled(running)
                            .on_click(cx.listener(move |page, _, _, cx| {
                                page.ask_check(target.clone(), cx)
                            })),
                    )
                    .children(close),
            )
    }
}

/// `state` as a group named "Check the machine": the running line while it
/// runs (its time passed at `now`), else every section with its lines.
pub(super) fn check_list(state: &CheckState, now: Instant, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (foreground, muted) = (theme.foreground, theme.muted_foreground);
    let list = v_flex()
        .id(CHECK_ID)
        .role(Role::Group)
        .test_support()
        .aria_label(CHECK_LABEL)
        .w_full()
        .gap_3();
    match state {
        CheckState::Running { connected, since } => {
            let text = check_running_text(*connected, *since, now);
            list.child(
                div()
                    .id(CHECK_RUNNING_ID)
                    .role(Role::Status)
                    .test_support()
                    .aria_label(text.clone())
                    .text_sm()
                    .text_color(muted)
                    .child(text),
            )
        }
        CheckState::Done(sections) => list.children(
            sections
                .iter()
                .enumerate()
                .map(|(index, section)| check_section(index, section, foreground, cx)),
        ),
    }
}

/// Section `index`: its title, a heading, then its lines, a list named by
/// the title.
fn check_section(
    index: usize,
    section: &CheckSectionVm,
    foreground: gpui_kit::Hsla,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let lines = section.lines.iter().enumerate().map(|(n, line)| {
        let (icon, color) = match line.severity {
            Severity::Fine => (IconName::CircleCheck, theme.success),
            Severity::Warning => (IconName::TriangleAlert, theme.warning),
            Severity::Blocker => (IconName::CircleX, theme.danger),
        };
        h_flex()
            .id(check_line_id(index, n))
            .role(Role::ListItem)
            .test_support()
            .aria_label(line_label(line))
            .w_full()
            .items_start()
            .gap_2()
            .child(Icon::new(icon).text_color(color).small().flex_none())
            .child(
                div().flex_1().min_w_0().child(
                    Label::new(line.text.clone())
                        .text_sm()
                        .text_color(foreground),
                ),
            )
    });
    v_flex()
        .gap_1()
        // A heading, as the page's and the panel's titles are, so a screen
        // reader's heading keys reach it.
        .child(
            div()
                .id(ElementId::Name(
                    format!("workspace-check-{index}-title").into(),
                ))
                .role(Role::Heading)
                .test_support()
                .aria_label(section.title)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .child(section.title),
        )
        .child(
            v_flex()
                .id(ElementId::Name(format!("workspace-check-{index}").into()))
                .role(Role::List)
                .test_support()
                .aria_label(section.title)
                .gap_1()
                .children(lines),
        )
}
