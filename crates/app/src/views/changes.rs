//! The Changes tool: the runs of plugins' actions, in the bottom pane.
//!
//! A heading row (`Changes`, and `Close`), the line that says whose runs
//! these are (the shown runtime's daemon: the runs belong to one daemon),
//! then the runs the shell's model holds, newest first, in one column that
//! scrolls. Each row says its status in the status's colour, its action, its
//! record, its plugin, its age and what the run says, one line each cut with
//! an ellipsis, and has a button that opens the approval sheet on that run
//! (`Review…` while it awaits a decision, else `Details…`) and, for a run of a
//! batch with two or more runs that await, one that opens the sheet on the
//! batch. Changes approves nothing itself: only the sheet does.
//!
//! In the rows' place stands one note, never a claim that there are no runs
//! while they are not known: not connected (no tool commands), loading, why
//! the runs could not be read with `Try again`, or that there are none yet.
//! Under the rows, `Show older` reads the next page until one comes back
//! empty.

use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use smithagents_core::ids::ActionRunId;

use crate::action_runs_vm::{
    changes_of_text, review_all_label, run_rows_for, RunRowVm, CHANGES_LABEL, NO_RUNS_TEXT,
    RUNS_UNREAD_TEXT, SHOW_OLDER_LABEL,
};
use crate::model::Connection;
use crate::sheet_vm::SheetRuns;
use crate::shell_state::ShellServices;
use crate::table_vm::{LOADING_TEXT, TRY_AGAIN_LABEL};
use crate::theme_adapter::{region_paint, region_token_paint, Region};
use crate::view_models::NOT_CONNECTED_TEXT;
use crate::views::action_runs_watch::{ActionRunsWatch, RunsRead};
use crate::views::pane_heading;
use crate::views::run_sheet;
use crate::views::tool_view::ToolViewEvent;

/// Element id of the view's frame, which holds its focus.
pub const CHANGES_VIEW_ID: &str = "changes-view";
/// Element id of the heading.
pub const CHANGES_TITLE_ID: &str = "changes-title";
/// Element id of the line that says whose runs these are.
pub const CHANGES_OF_ID: &str = "changes-of";
/// Element id of the note that stands in the rows' place (or, with rows, of
/// why an older page could not be read).
pub const CHANGES_NOTE_ID: &str = "changes-note";
pub const CHANGES_TRY_AGAIN_ID: &str = "changes-try-again";
pub const CHANGES_OLDER_ID: &str = "changes-older";
pub const CHANGES_CLOSE_ID: &str = "changes-close";
const CHANGES_ROWS_ID: &str = "changes-rows";
const CLOSE_LABEL: &str = "Close";

fn named(what: &str, run: ActionRunId) -> ElementId {
    ElementId::Name(format!("changes-{what}-{run}").into())
}

/// One run's row, a group named [`RunRowVm::accessible_label`].
pub fn changes_row_id(run: ActionRunId) -> ElementId {
    named("row", run)
}

/// The button that opens the run's sheet: `Review…` or `Details…`.
pub fn changes_open_id(run: ActionRunId) -> ElementId {
    named("open", run)
}

/// The button that opens the sheet of the run's whole batch:
/// `Review all <n>…`.
pub fn changes_review_all_id(run: ActionRunId) -> ElementId {
    named("review-all", run)
}

/// The Changes view.
pub struct ChangesView {
    services: ShellServices,
    watch: Entity<ActionRunsWatch>,
    focus: FocusHandle,
    _subscriptions: Vec<gpui_kit::Subscription>,
}

impl ChangesView {
    pub(crate) fn new(
        services: ShellServices,
        watch: Entity<ActionRunsWatch>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&services.plugins, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&watch, |_, _, cx| cx.notify()),
        ];
        Self {
            services,
            watch,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }
}

impl EventEmitter<ToolViewEvent> for ChangesView {}

impl Focusable for ChangesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What stands in the rows' place.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Note {
    /// No rows to say: this text, and `Try again` when the read failed.
    Text(String, bool),
    /// The rows.
    Rows,
}

/// The note, or the rows, from what the shell knows: whether it has tool
/// commands, whether the model is connected, whether it knows the runs, how
/// many it holds and where the first read stands. Never says "no runs" while
/// the runs are not known.
fn note(commands: bool, connected: bool, known: bool, held: usize, first: &RunsRead) -> Note {
    if !commands {
        return Note::Text(NOT_CONNECTED_TEXT.to_owned(), false);
    }
    if let RunsRead::Failed(reason) = first {
        return Note::Text(format!("{RUNS_UNREAD_TEXT}{reason}"), true);
    }
    if !known {
        let text = if connected {
            LOADING_TEXT
        } else {
            NOT_CONNECTED_TEXT
        };
        return Note::Text(text.to_owned(), false);
    }
    if held == 0 {
        return Note::Text(NO_RUNS_TEXT.to_owned(), false);
    }
    Note::Rows
}

/// A line of text that is cut with an ellipsis rather than wrapped.
pub(crate) fn cut(text: impl Into<SharedString>, color: Hsla) -> gpui_kit::Div {
    div()
        .min_w_0()
        .truncate()
        .text_xs()
        .text_color(color)
        .child(text.into())
}

impl Render for ChangesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let (surface, foreground) = region_paint(native, Region::RightPane, cx);
        let muted = region_token_paint(native, Region::RightPane, "muted-foreground", cx);
        let destructive = region_token_paint(native, Region::RightPane, "destructive", cx);
        let border = region_token_paint(native, Region::RightPane, "border", cx);
        let (commands, connected, known, complete, rows, runtime) = {
            let plugins_state = self.services.plugins.read(cx);
            let conn = self.services.connection.read(cx);
            let meta = self.services.meta.read(cx);
            let runs = plugins_state.action_runs();
            (
                conn.tool_commands().is_some(),
                conn.connection() == Connection::Connected,
                runs.known(),
                runs.complete(),
                run_rows_for(
                    runs,
                    plugins_state.plugins(),
                    conn.now().with_timezone(&Utc),
                ),
                meta.runtime_name().to_owned(),
            )
        };
        let (first, older) = {
            let watch = self.watch.read(cx);
            (watch.first().clone(), watch.older().clone())
        };
        let note = note(commands, connected, known, rows.len(), &first);

        let body = match &note {
            Note::Text(text, retry) => {
                let color = if *retry { destructive } else { muted };
                let retry = *retry;
                note_line(
                    CHANGES_NOTE_ID,
                    text.clone(),
                    color,
                    retry.then(|| {
                        Button::new(CHANGES_TRY_AGAIN_ID)
                            .label(TRY_AGAIN_LABEL)
                            .outline()
                            .small()
                            .flex_none()
                            .accessibility_label(TRY_AGAIN_LABEL)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.watch.update(cx, |watch, cx| watch.read_again(cx))
                            }))
                    }),
                )
                .into_any_element()
            }
            Note::Rows => {
                let older_reading = older == RunsRead::Reading;
                let older_failed = match &older {
                    RunsRead::Failed(reason) => Some(format!("{RUNS_UNREAD_TEXT}{reason}")),
                    _ => None,
                };
                // The rows scroll; what is under them stays in view.
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .id(CHANGES_ROWS_ID)
                            .test_support()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scroll()
                            .child(
                                v_flex().w_full().children(
                                    rows.iter()
                                        .map(|row| self.row(row, foreground, muted, border, cx)),
                                ),
                            ),
                    )
                    .when_some(older_failed, |this, text| {
                        this.child(note_line(CHANGES_NOTE_ID, text, destructive, None))
                    })
                    .when(!complete, |this| {
                        this.child(
                            h_flex().flex_none().w_full().px_3().py_2().child(
                                Button::new(CHANGES_OLDER_ID)
                                    .label(SHOW_OLDER_LABEL)
                                    .outline()
                                    .small()
                                    .accessibility_label(SHOW_OLDER_LABEL)
                                    .disabled(older_reading || !connected)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.watch.update(cx, |watch, cx| watch.read_older(cx))
                                    })),
                            ),
                        )
                    })
                    .into_any_element()
            }
        };

        v_flex()
            .id(CHANGES_VIEW_ID)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .bg(surface)
            .text_color(foreground)
            .child(
                h_flex()
                    .flex_none()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .child(
                        pane_heading(CHANGES_TITLE_ID, CHANGES_LABEL, foreground)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        Button::new(CHANGES_CLOSE_ID)
                            .label(CLOSE_LABEL)
                            .ghost()
                            .small()
                            .accessibility_label(CLOSE_LABEL)
                            .on_click(cx.listener(|_, _, _, cx| {
                                tracing::debug!(source = "changes", "close");
                                cx.emit(ToolViewEvent::Close)
                            })),
                    ),
            )
            .child(line(CHANGES_OF_ID, changes_of_text(&runtime), muted))
            .child(body)
    }
}

impl ChangesView {
    /// One run's row.
    fn row(
        &self,
        row: &RunRowVm,
        foreground: Hsla,
        muted: Hsla,
        border: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let status = region_token_paint(
            self.services.appearance.read(cx).native_theme(),
            Region::RightPane,
            row.status.token(),
            cx,
        );
        let id = row.id;
        let open = Button::new(changes_open_id(id))
            .label(row.open_label)
            .outline()
            .small()
            .accessibility_label(row.open_label)
            .on_click(cx.listener(move |this, _, window, cx| {
                tracing::debug!(run = %id, "opening a run from Changes");
                run_sheet::open(this.services.clone(), SheetRuns::One(id), window, cx)
            }));
        let review_all = row.review_all.map(|(batch, count)| {
            let label = review_all_label(count);
            Button::new(changes_review_all_id(id))
                .label(label.clone())
                .outline()
                .small()
                .accessibility_label(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    tracing::debug!(batch = %batch, count, "opening a batch from Changes");
                    run_sheet::open(this.services.clone(), SheetRuns::Batch(batch), window, cx)
                }))
        });
        let label = SharedString::from(row.accessible_label());
        v_flex()
            .id(changes_row_id(id))
            .role(Role::Group)
            .test_support()
            .aria_label(label)
            .w_full()
            .min_w_0()
            .px_3()
            .py_2()
            .gap_1()
            .border_b_1()
            .border_color(border)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(
                        cut(row.status.text(), status)
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(cut(row.action.clone(), foreground).flex_1()),
            )
            .child(cut(row.record.clone(), foreground).w_full())
            .child(cut(row.plugin.clone(), muted).w_full())
            .child(cut(row.age.clone(), muted).w_full())
            .when(!row.says.is_empty(), |this| {
                this.child(cut(row.says.clone(), muted).w_full())
            })
            .child(h_flex().w_full().gap_2().child(open).children(review_all))
    }
}

/// A status line under the heading, named by its text.
pub(crate) fn line(id: &'static str, text: String, color: Hsla) -> impl IntoElement {
    let text = SharedString::from(text);
    div()
        .id(id)
        .role(Role::Label)
        .test_support()
        .aria_label(text.clone())
        .flex_none()
        .w_full()
        .px_3()
        .pb_2()
        .text_xs()
        .text_color(color)
        .child(text)
}

/// What stands in the rows' place: `text`, a status named by it, on at most
/// two lines, with `retry` beside it when given.
pub(crate) fn note_line(
    id: &'static str,
    text: String,
    color: Hsla,
    retry: Option<Button>,
) -> impl IntoElement {
    let text = SharedString::from(text);
    h_flex()
        .w_full()
        .px_3()
        .py_2()
        .gap_2()
        .items_center()
        .child(
            div()
                .id(id)
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(color)
                .line_clamp(2)
                .child(text),
        )
        .children(retry)
}
