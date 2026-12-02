//! The steps of an upgrade, a reinstall or a restart of the daemon on a
//! runtime on another machine, in the page's panel
//! ([`WorkspacesPage::show_steps`]).
//!
//! The panel, above the cards: the steps' title, a heading; the rows, a
//! list named by that title, each a list item whose name says its state in
//! words ([`StepsVm::row_label`]: "pending", "running", "done" or "failed")
//! and which is drawn with an icon of its own shape, so a state is never
//! told by colour alone; the check's warnings, each named "Warning: …"; the
//! note; what the run left, a status; then `Try again`, when the steps'
//! ending offers it, and `Close`, once the run has ended. Its own focus,
//! which it takes once the question before the run is confirmed, is just
//! before the buttons in the Tab order.
//!
//! It draws what it was given ([`StepsVm`]); the only thing it reads is
//! GPUI's clock, for the time a running row says. Every sentence is the
//! steps' own ([`crate::install_vm`]): none is written here. `Try again`
//! runs nothing: the page says [`PageEvent::TryAgain`], and the root asks
//! the run's question again.
//!
//! `Cancel` is drawn on the row of "Copy the daemon", at its end, while the
//! copy runs and has told how far it is ([`StepsVm::offers_cancel`]), and
//! at no other time; its name says which runtime the copy goes to. It only
//! says [`PageEvent::CancelCopy`]: the root ends the copy.
//!
//! `Show daemon log` is drawn on the row of "Start the daemon", at its end,
//! once that step has failed, and at no other time ([`STEPS_LOG_ID`]); its
//! name says which runtime's daemon. It only says [`PageEvent::StepsLog`]:
//! the root reads the log, once, and shows it in the steps' place; the
//! log's `Close` shows the steps again, as they then stand.

use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit::{
    div, Context, ElementId, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::{PageEvent, WorkspacesPage, CANCEL_COPY_ID, PANEL_CLOSE_ID};
use crate::check_vm::{line_label, CheckLineVm, Severity};
use crate::install_vm::{
    cancel_copy_label, close_label, show_log_label, try_again_label, StepState, StepsVm,
    CLOSE_LABEL, COPY_STEP, LOG_LABEL, START_STEP, TRY_AGAIN_LABEL,
};
use crate::views::pane_heading;
use crate::workspace_vm::CANCEL_LABEL;

/// Element id of the steps' list: one list item per step.
pub const STEPS_ID: &str = "workspace-steps";
/// Element id of the steps' title.
pub const STEPS_TITLE_ID: &str = "workspace-steps-title";
/// Element id of `Try again`, drawn when the steps' ending offers it.
pub const TRY_AGAIN_ID: &str = "workspace-steps-try-again";
/// Element id of the list of the check's warnings, under the rows (absent
/// when there is none).
pub const STEPS_WARNINGS_ID: &str = "workspace-steps-warnings";
/// Element id of the note under the rows (absent when there is none).
pub const STEPS_NOTE_ID: &str = "workspace-steps-note";
/// Element id of what the run left, under the rows (a status; absent while
/// the run goes on, and after an ending that has nothing to say).
pub const STEPS_ENDING_ID: &str = "workspace-steps-ending";
/// Element id of the `Show daemon log` a failed "Start the daemon" offers,
/// at the end of its row; drawn on no other row and in no other state.
pub const STEPS_LOG_ID: &str = "workspace-steps-log";
/// Element id of the steps' panel.
const STEPS_PANEL_ID: &str = "workspace-steps-panel";

/// Row `n` of the steps (from 0): "workspace-step-<n>"; its name is `StepsVm::row_label`.
pub fn step_row_id(n: usize) -> ElementId {
    ElementId::Name(format!("workspace-step-{n}").into())
}

/// The steps' panel for `vm`, `focus` its own, `running` whether any
/// operation runs (`Try again` is then disabled), `now` GPUI's clock.
pub(super) fn steps_panel(
    vm: &StepsVm,
    focus: &FocusHandle,
    running: bool,
    now: Instant,
    cx: &Context<WorkspacesPage>,
) -> impl IntoElement {
    let theme = cx.theme();
    let (border, foreground, muted) = (theme.border, theme.foreground, theme.muted_foreground);
    let rows = vm.rows.iter().enumerate().map(|(n, row)| {
        let (icon, color) = match row.state {
            StepState::Pending => (IconName::Circle, muted),
            StepState::Running { .. } => (IconName::LoaderCircle, foreground),
            StepState::Done(_) => (IconName::CircleCheck, theme.success),
            StepState::Failed(_) => (IconName::CircleX, theme.danger),
        };
        let text = Some(vm.row_text(n, now)).filter(|text| !text.is_empty());
        // On the row of the copy, while it runs and has told how far it is.
        let cancel = (row.label == COPY_STEP && vm.offers_cancel()).then(|| {
            Button::new(CANCEL_COPY_ID)
                .label(CANCEL_LABEL)
                .accessibility_label(cancel_copy_label(&vm.name))
                .outline()
                .small()
                .on_click(cx.listener(|_, _, _, cx| {
                    tracing::debug!("the steps' Cancel, on the start page");
                    cx.emit(PageEvent::CancelCopy);
                }))
        });
        // On the row of a start that failed: the daemon's log there may say
        // why. Reading it is an operation, so it waits for one under way.
        let failed_start = row.label == START_STEP && matches!(row.state, StepState::Failed(_));
        let log = failed_start.then(|| {
            Button::new(STEPS_LOG_ID)
                .label(LOG_LABEL)
                .accessibility_label(show_log_label(&vm.name))
                .outline()
                .small()
                .disabled(running)
                .on_click(cx.listener(|_, _, window, cx| {
                    tracing::debug!("the steps' Show daemon log, on the start page");
                    cx.emit(PageEvent::StepsLog);
                    // After the root has shown the log's panel in the
                    // steps' place, which the page's event reaches first:
                    // the focus goes to the panel, not away with the button.
                    let page = cx.entity().downgrade();
                    window.defer(cx, move |window, cx| {
                        let _ = page.update(cx, |page, cx| page.focus_panel(window, cx));
                    });
                }))
        });
        h_flex()
            .id(step_row_id(n))
            .role(Role::ListItem)
            .test_support()
            .aria_label(vm.row_label(n, now))
            .w_full()
            .items_start()
            .gap_2()
            .child(Icon::new(icon).text_color(color).small().flex_none())
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(row.label).text_sm().text_color(foreground))
                    .children(text.map(|text| Label::new(text).text_xs().text_color(muted))),
            )
            .children(cancel)
            .children(log)
    });
    let warnings = (!vm.warnings.is_empty()).then(|| {
        let lines = vm.warnings.iter().enumerate().map(|(n, text)| {
            let line = CheckLineVm {
                severity: Severity::Warning,
                text: text.clone(),
            };
            h_flex()
                .id(ElementId::Name(
                    format!("workspace-steps-warning-{n}").into(),
                ))
                .role(Role::ListItem)
                .test_support()
                .aria_label(line_label(&line))
                .w_full()
                .items_start()
                .gap_2()
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .text_color(theme.warning)
                        .small()
                        .flex_none(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Label::new(line.text).text_sm().text_color(foreground)),
                )
        });
        v_flex()
            .id(STEPS_WARNINGS_ID)
            .role(Role::List)
            .test_support()
            .w_full()
            .gap_1()
            .children(lines)
    });
    let note = vm.note.clone().map(|text| {
        div()
            .id(STEPS_NOTE_ID)
            .role(Role::Paragraph)
            .test_support()
            .aria_label(text.clone())
            .text_sm()
            .text_color(muted)
            .child(text)
    });
    let ending = vm.ending.clone().map(|text| {
        div()
            .id(STEPS_ENDING_ID)
            .role(Role::Status)
            .test_support()
            .aria_label(text.clone())
            .text_sm()
            .text_color(foreground)
            .child(text)
    });
    let try_again = vm.try_again.then(|| {
        Button::new(TRY_AGAIN_ID)
            .label(TRY_AGAIN_LABEL)
            .accessibility_label(try_again_label(&vm.title))
            .outline()
            .small()
            .disabled(running)
            .on_click(cx.listener(|_, _, _, cx| {
                tracing::debug!("the steps' Try again, on the start page");
                cx.emit(PageEvent::TryAgain);
            }))
    });
    let close = vm.ended.then(|| {
        Button::new(PANEL_CLOSE_ID)
            .label(CLOSE_LABEL)
            .accessibility_label(close_label(&vm.title))
            .outline()
            .small()
            .on_click(cx.listener(|_, _, _, cx| {
                tracing::debug!("the steps' Close, on the start page");
                cx.emit(PageEvent::ClosePanel);
            }))
    });
    v_flex()
        .id(STEPS_PANEL_ID)
        .role(Role::Group)
        .test_support()
        .aria_label(vm.title.clone())
        .track_focus(focus)
        .w_full()
        .gap_3()
        .p_4()
        .rounded_md()
        .border_1()
        .border_color(border)
        .child(pane_heading(STEPS_TITLE_ID, vm.title.clone(), foreground))
        .child(
            v_flex()
                .id(STEPS_ID)
                .role(Role::List)
                .test_support()
                .aria_label(vm.title.clone())
                .w_full()
                .gap_2()
                .children(rows),
        )
        .children(warnings)
        .children(note)
        .children(ending)
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .justify_end()
                .children(try_again)
                .children(close),
        )
}
