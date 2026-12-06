//! The Alerts entry: the open alerts and the monitors of the shown runtime's
//! daemon, in the bottom pane. Read only.
//!
//! A heading row (`Alerts`, and `Close`), the line that says whose alerts
//! these are (the shown runtime's daemon: each daemon owns its own), then one
//! note or the two sections, in one column that scrolls. Each row says its
//! level or state as a chip in its token, then its facts one line each, cut
//! with an ellipsis, as Changes draws its rows. A row's text is a view
//! model's ([`crate::alerts_vm`]): what a service typed is already one clean,
//! cut line there.
//!
//! In the sections' place stands one note, never a claim that there is
//! nothing while the lists are not known: not connected (no monitor commands,
//! or no connection), loading, or why they could not be read with `Try again`.
//! Only when the model knows its lists do the sections say `No open alerts.`
//! and `No monitors yet. …`, each under its own heading.

use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use smithagents_core::ids::AlertId;
use smithagents_theme::native::NativeTheme;

use crate::alerts_vm::{
    alert_rows, alerts_of_text, monitor_rows, AlertRowVm, MonitorRowVm, ALERTS_LABEL, CAP_TEXT,
    MONITORS_HEADING, NO_ALERTS_TEXT, NO_MONITORS_TEXT, OPEN_ALERTS_HEADING, UNREAD_TEXT,
};
use crate::model::Connection;
use crate::shell_state::ShellServices;
use crate::table_vm::{Cell, LOADING_TEXT, TRY_AGAIN_LABEL};
use crate::theme_adapter::{region_paint, token_paint, Region};
use crate::view_models::NOT_CONNECTED_TEXT;
use crate::views::alerts_watch::{AlertsRead, AlertsWatch};
use crate::views::changes::{cut, line, note_line};
use crate::views::pane_heading;
use crate::views::tool_view::ToolViewEvent;

/// Element id of the view's frame, which holds its focus.
pub const ALERTS_VIEW_ID: &str = "alerts-view";
/// Element id of the heading.
pub const ALERTS_TITLE_ID: &str = "alerts-title";
/// Element id of the line that says whose alerts these are.
pub const ALERTS_OF_ID: &str = "alerts-of";
/// Element id of the note that stands in the sections' place.
pub const ALERTS_NOTE_ID: &str = "alerts-note";
pub const ALERTS_TRY_AGAIN_ID: &str = "alerts-try-again";
pub const ALERTS_CLOSE_ID: &str = "alerts-close";
const ALERTS_ROWS_ID: &str = "alerts-rows";
const OPEN_HEADING_ID: &str = "alerts-open-heading";
const MONITORS_HEADING_ID: &str = "alerts-monitors-heading";
const NO_ALERTS_ID: &str = "alerts-none";
const NO_MONITORS_ID: &str = "alerts-no-monitors";
const CAP_ID: &str = "alerts-cap";
const CLOSE_LABEL: &str = "Close";
/// The size of the dot that carries a chip's token.
const DOT_SIZE: f32 = 6.;

/// One open alert's row, a group named [`AlertRowVm::accessible_label`].
pub fn alert_row_id(id: AlertId) -> ElementId {
    ElementId::Name(format!("alerts-alert-{id}").into())
}

/// One monitor's row, a group named [`MonitorRowVm::accessible_label`].
pub fn monitor_row_id(id: &str) -> ElementId {
    ElementId::Name(format!("alerts-monitor-{id}").into())
}

/// The dot of an alert's level chip, in the level's token.
pub fn alert_level_dot_id(id: AlertId) -> ElementId {
    ElementId::Name(format!("alerts-alert-{id}-level").into())
}

/// The dot of a monitor's state chip, in the state's token.
pub fn monitor_state_dot_id(id: &str) -> ElementId {
    ElementId::Name(format!("alerts-monitor-{id}-state").into())
}

/// The Alerts view.
pub struct AlertsView {
    services: ShellServices,
    watch: Entity<AlertsWatch>,
    focus: FocusHandle,
    _subscriptions: Vec<gpui_kit::Subscription>,
}

impl AlertsView {
    pub(crate) fn new(
        services: ShellServices,
        watch: Entity<AlertsWatch>,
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

impl EventEmitter<ToolViewEvent> for AlertsView {}

impl Focusable for AlertsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What stands in the sections' place.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Note {
    /// No sections to say: this text, and `Try again` when the read failed.
    Text(String, bool),
    /// The sections.
    Sections,
}

/// The note, or the sections, from what the shell knows: whether it has
/// monitor commands, whether the model is connected, whether it knows its
/// lists and where the last read stands. Never lets the sections say "none"
/// while the lists are not known.
fn note(commands: bool, connected: bool, known: bool, last: &AlertsRead) -> Note {
    if !commands {
        return Note::Text(NOT_CONNECTED_TEXT.to_owned(), false);
    }
    if let AlertsRead::Failed(reason) = last {
        return Note::Text(format!("{UNREAD_TEXT}{reason}"), true);
    }
    if !known {
        let text = if connected {
            LOADING_TEXT
        } else {
            NOT_CONNECTED_TEXT
        };
        return Note::Text(text.to_owned(), false);
    }
    Note::Sections
}

/// What the view reads from the shell at each render.
struct Facts {
    commands: bool,
    connected: bool,
    known: bool,
    capped: bool,
    alerts: Vec<AlertRowVm>,
    monitors: Vec<MonitorRowVm>,
    runtime: String,
}

/// The colours a row is drawn in.
#[derive(Clone, Copy)]
struct Paint {
    foreground: Hsla,
    muted: Hsla,
    border: Hsla,
}

/// A chip's words and token; `None` for any other cell.
fn chip_parts(cell: &Cell) -> Option<(&str, &'static str)> {
    match cell {
        Cell::Chip { label, token } => Some((label, token)),
        _ => None,
    }
}

impl Render for AlertsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let (surface, foreground) = region_paint(native, Region::RightPane, cx);
        let paint = Paint {
            foreground,
            muted: token_paint(native, "muted-foreground", cx),
            border: cx.theme().border,
        };
        let destructive = token_paint(native, "destructive", cx);
        let facts = self.facts(cx);
        let last = self.watch.read(cx).read().clone();
        let body = match note(facts.commands, facts.connected, facts.known, &last) {
            Note::Text(text, retry) => {
                let color = if retry { destructive } else { paint.muted };
                self.note_body(text, color, retry, cx)
            }
            Note::Sections => self.sections(&facts, paint, cx),
        };
        v_flex()
            .id(ALERTS_VIEW_ID)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .bg(surface)
            .text_color(foreground)
            .child(self.heading(foreground, cx))
            .child(line(
                ALERTS_OF_ID,
                alerts_of_text(&facts.runtime),
                paint.muted,
            ))
            .child(body)
    }
}

impl AlertsView {
    /// The rows the model holds now, and what decides the note.
    fn facts(&self, cx: &App) -> Facts {
        let plugins_state = self.services.plugins.read(cx);
        let conn = self.services.connection.read(cx);
        let now = conn.now();
        let (utc, offset) = (now.with_timezone(&Utc), *now.offset());
        let monitors = plugins_state.monitors();
        Facts {
            commands: conn.monitor_commands().is_some(),
            connected: conn.connection() == Connection::Connected,
            known: monitors.known(),
            capped: monitors.capped(),
            alerts: alert_rows(monitors, plugins_state.plugins(), utc, offset),
            monitors: monitor_rows(monitors, plugins_state.plugins(), utc, offset),
            runtime: self.services.meta.read(cx).runtime_name().to_owned(),
        }
    }

    /// The heading row: `Alerts` and `Close`.
    fn heading(&self, foreground: Hsla, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .flex_none()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .child(
                pane_heading(ALERTS_TITLE_ID, ALERTS_LABEL, foreground)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(
                Button::new(ALERTS_CLOSE_ID)
                    .label(CLOSE_LABEL)
                    .ghost()
                    .small()
                    .accessibility_label(CLOSE_LABEL)
                    .on_click(cx.listener(|_, _, _, cx| {
                        tracing::debug!(source = "alerts", "close");
                        cx.emit(ToolViewEvent::Close)
                    })),
            )
    }

    /// The note in the sections' place, with `Try again` when `retry`.
    fn note_body(
        &self,
        text: String,
        color: Hsla,
        retry: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let button = retry.then(|| {
            Button::new(ALERTS_TRY_AGAIN_ID)
                .label(TRY_AGAIN_LABEL)
                .outline()
                .small()
                .flex_none()
                .accessibility_label(TRY_AGAIN_LABEL)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.watch.update(cx, |watch, cx| watch.read_again(cx))
                }))
        });
        note_line(ALERTS_NOTE_ID, text, color, button).into_any_element()
    }

    /// The two sections, in one column that scrolls.
    fn sections(&self, facts: &Facts, paint: Paint, cx: &App) -> gpui_kit::AnyElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .id(ALERTS_ROWS_ID)
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .w_full()
                            .child(self.alert_section(facts, paint, cx))
                            .child(self.monitor_section(facts, paint, cx)),
                    ),
            )
            .into_any_element()
    }

    /// `Open alerts`, its rows or `No open alerts.`, and the cap note.
    fn alert_section(&self, facts: &Facts, paint: Paint, cx: &App) -> impl IntoElement {
        v_flex()
            .w_full()
            .child(section_heading(OPEN_HEADING_ID, OPEN_ALERTS_HEADING, paint))
            .when(facts.alerts.is_empty(), |this| {
                this.child(line(NO_ALERTS_ID, NO_ALERTS_TEXT.to_owned(), paint.muted))
            })
            .children(
                facts
                    .alerts
                    .iter()
                    .map(|row| self.alert_row(row, paint, cx)),
            )
            .when(facts.capped, |this| {
                this.child(line(CAP_ID, CAP_TEXT.to_owned(), paint.muted))
            })
    }

    /// `Monitors`, and its rows or `No monitors yet. …`.
    fn monitor_section(&self, facts: &Facts, paint: Paint, cx: &App) -> impl IntoElement {
        v_flex()
            .w_full()
            .child(section_heading(
                MONITORS_HEADING_ID,
                MONITORS_HEADING,
                paint,
            ))
            .when(facts.monitors.is_empty(), |this| {
                this.child(line(
                    NO_MONITORS_ID,
                    NO_MONITORS_TEXT.to_owned(),
                    paint.muted,
                ))
            })
            .children(
                facts
                    .monitors
                    .iter()
                    .map(|row| self.monitor_row(row, paint, cx)),
            )
    }

    /// One open alert's row.
    fn alert_row(&self, row: &AlertRowVm, paint: Paint, cx: &App) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let label = SharedString::from(row.accessible_label());
        v_flex()
            .id(alert_row_id(row.id))
            .role(Role::Group)
            .test_support()
            .aria_label(label)
            .w_full()
            .min_w_0()
            .px_3()
            .py_2()
            .gap_1()
            .border_b_1()
            .border_color(paint.border)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(chip(alert_level_dot_id(row.id), &row.level, native, cx))
                    .child(cut(row.message.clone(), paint.foreground).flex_1()),
            )
            .child(cut(row.monitor.clone(), paint.muted).w_full())
            .when(!row.record.is_empty(), |this| {
                this.child(cut(row.record.clone(), paint.muted).w_full())
            })
            .child(cut(row.open_for.clone(), paint.muted).w_full())
            .when_some(row.mute.clone(), |this, mute| {
                this.child(cut(mute, paint.muted).w_full())
            })
    }

    /// One monitor's row.
    fn monitor_row(&self, row: &MonitorRowVm, paint: Paint, cx: &App) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let label = SharedString::from(row.accessible_label());
        v_flex()
            .id(monitor_row_id(&row.id))
            .role(Role::Group)
            .test_support()
            .aria_label(label)
            .w_full()
            .min_w_0()
            .px_3()
            .py_2()
            .gap_1()
            .border_b_1()
            .border_color(paint.border)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(chip(monitor_state_dot_id(&row.id), &row.state, native, cx))
                    .child(cut(row.label.clone(), paint.foreground).flex_1()),
            )
            .child(cut(row.target.clone(), paint.muted).w_full())
            .when(row.open_alerts > 0, |this| {
                this.child(cut(format!("{} open", row.open_alerts), paint.muted).w_full())
            })
            .when(!row.checked.is_empty(), |this| {
                this.child(cut(row.checked.clone(), paint.muted).w_full())
            })
            .when_some(row.mute.clone(), |this, mute| {
                this.child(cut(mute, paint.muted).w_full())
            })
            .children(row.notes.iter().enumerate().map(|(n, note)| {
                // A note is a line of the daemon's own, named by its text.
                cut(note.clone(), paint.muted)
                    .id(ElementId::Name(
                        format!("alerts-monitor-{}-note-{n}", row.id).into(),
                    ))
                    .role(Role::Label)
                    .test_support()
                    .aria_label(SharedString::from(note.clone()))
                    .w_full()
            }))
    }
}

/// A section's heading, padded like the rows.
fn section_heading(id: &'static str, title: &'static str, paint: Paint) -> impl IntoElement {
    div()
        .w_full()
        .px_3()
        .pt_2()
        .pb_1()
        .child(pane_heading(id, title, paint.foreground).truncate())
}

/// A chip: a dot named `dot` in the cell's token, then its words in the same
/// token. A cell that is not a chip draws nothing.
fn chip(
    dot: ElementId,
    cell: &Cell,
    native: Option<&NativeTheme>,
    cx: &App,
) -> gpui_kit::AnyElement {
    let Some((words, token)) = chip_parts(cell) else {
        return div().into_any_element();
    };
    let color = token_paint(native, token, cx);
    h_flex()
        .flex_none()
        .gap_1()
        .items_center()
        .child(
            div()
                .id(dot)
                .test_support()
                .flex_none()
                .size(px(DOT_SIZE))
                .rounded_full()
                .bg(color),
        )
        .child(
            cut(words.to_owned(), color)
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD),
        )
        .into_any_element()
}
