//! The end of the log of a runtime's daemon on another machine, in the
//! page's panel ([`WorkspacesPage::show_log`]), in the place of a row's
//! check or of a run's steps.
//!
//! The panel, above the cards: the title
//! ([`daemon_log_title`](crate::install_vm::daemon_log_title)), a heading;
//! while the log is read, one line that says so with the time passed
//! ([`LOG_READING_ID`]), read from GPUI's clock each time it is drawn; then
//! the caption, which says how much is shown
//! ([`daemon_log_caption`](crate::install_vm::daemon_log_caption)), the
//! note, which says what the view hides and what it cannot
//! ([`LOG_NOTE_TEXT`]), the lines, and `Close`. A read that failed shows
//! its sentence ([`LOG_ERROR_ID`]) in the place of the caption, the note
//! and the lines.
//!
//! The lines are a list named by the title ([`LOG_ID`]), drawn in the
//! monospaced font, each a list item whose name is its text. The list is
//! one Tab stop, between the panel's own focus and `Close`; with the focus
//! on it, the arrow keys scroll it by a line and Page Up and Page Down by
//! what it shows, less a line.
//!
//! It draws what it was given: the lines as the library handed them
//! ([`DaemonLog`]), cleaned, cut and with what it hid marked there. They
//! are what another machine wrote: this panel is the only thing that holds
//! them, they go with it, and nothing here logs them, saves them or copies
//! them anywhere.

use std::time::Instant;

use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::{
    div, point, px, Context, ElementId, FocusHandle, Hsla, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Pixels, Role, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
};
use smithagents_client::remote::DaemonLog;

use super::{PageEvent, WorkspacesPage, PANEL_CLOSE_ID};
use crate::install_vm::{
    close_label, daemon_log_caption, log_reading_text, CLOSE_LABEL, LOG_NOTE_TEXT,
};
use crate::views::pane_heading;

/// Element id of the log's lines: a list, one list item per line
/// ([`log_line_id`]). One Tab stop.
pub const LOG_ID: &str = "workspace-daemon-log";
/// Element id of the panel's title.
pub const LOG_TITLE_ID: &str = "workspace-daemon-log-title";
/// Element id of the caption, which says how much of the log is shown.
pub const LOG_CAPTION_ID: &str = "workspace-daemon-log-caption";
/// Element id of the note, which says what the view hides and what it
/// cannot.
pub const LOG_NOTE_ID: &str = "workspace-daemon-log-note";
/// Element id of the line that says the log is read and the time passed,
/// while it is.
pub const LOG_READING_ID: &str = "workspace-daemon-log-reading";
/// Element id of why the log could not be read, in the place of the
/// caption, the note and the lines (a status).
pub const LOG_ERROR_ID: &str = "workspace-daemon-log-error";
/// Element id of the panel.
const LOG_PANEL_ID: &str = "workspace-daemon-log-panel";

/// The most of the lines the list shows at once: the rest is scrolled to.
const LIST_HEIGHT: Pixels = px(320.);
/// How far an arrow key scrolls the lines.
const LINE_STEP: Pixels = px(20.);

/// Line `n` of the log (from 0): "workspace-daemon-log-<n>".
pub fn log_line_id(n: usize) -> ElementId {
    ElementId::Name(format!("workspace-daemon-log-{n}").into())
}

/// How a read of the log stands.
pub(super) enum LogState {
    /// It is read, since `since` on GPUI's clock.
    Reading { since: Instant },
    /// What the library answered.
    Read(DaemonLog),
    /// Why it could not be read: a sentence.
    Failed(String),
}

/// A daemon's log, shown in the page's panel. The only holder of its lines.
pub(super) struct LogPanel {
    /// [`daemon_log_title`](crate::install_vm::daemon_log_title) of the
    /// runtime's shown name.
    title: String,
    state: LogState,
    /// The list's own focus: its one Tab stop.
    focus: FocusHandle,
    /// Where the list is scrolled to.
    scroll: ScrollHandle,
}

impl LogPanel {
    /// The panel titled `title`, in `state`, its list at its top.
    pub(super) fn new(title: String, state: LogState, cx: &mut Context<WorkspacesPage>) -> Self {
        Self {
            title,
            state,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
        }
    }

    /// Whether it holds lines of a log: a read that ended with an answer.
    pub(super) fn holds_lines(&self) -> bool {
        matches!(self.state, LogState::Read(_))
    }

    /// Whether the log is still read.
    pub(super) fn reading(&self) -> bool {
        matches!(self.state, LogState::Reading { .. })
    }

    /// Scrolls the lines for `key` pressed on the list: an arrow key by a
    /// line, Page Up and Page Down by what the list shows, less a line;
    /// never past either end. Whether `key` is one of them.
    pub(super) fn scroll_by_key(&self, key: &str) -> bool {
        let shown = self.scroll.bounds().size.height;
        let page = (shown - LINE_STEP).max(LINE_STEP);
        let offset = self.scroll.offset();
        // The offset is zero at the top and falls as the list scrolls down.
        let y = match key {
            "down" => offset.y - LINE_STEP,
            "up" => offset.y + LINE_STEP,
            "pagedown" => offset.y - page,
            "pageup" => offset.y + page,
            _ => return false,
        };
        let lowest = -self.scroll.max_offset().y;
        self.scroll
            .set_offset(point(offset.x, y.max(lowest).min(px(0.))));
        true
    }

    /// The panel, `focus` its own, `now` GPUI's clock.
    pub(super) fn render(
        &self,
        focus: &FocusHandle,
        now: Instant,
        window: &Window,
        cx: &Context<WorkspacesPage>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let (border, foreground, muted) = (theme.border, theme.foreground, theme.muted_foreground);
        let panel = v_flex()
            .id(LOG_PANEL_ID)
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
            .child(pane_heading(LOG_TITLE_ID, self.title.clone(), foreground));
        let panel = match &self.state {
            LogState::Reading { since } => panel.child(line(
                LOG_READING_ID,
                Role::Status,
                log_reading_text(*since, now),
                muted,
            )),
            LogState::Failed(text) => {
                panel.child(line(LOG_ERROR_ID, Role::Status, text.clone(), foreground))
            }
            LogState::Read(log) => {
                let caption = daemon_log_caption(log);
                let note = LOG_NOTE_TEXT.to_owned();
                // The focused list is ringed: where the keys go is seen.
                let ring = if self.focus.is_focused(window) {
                    theme.ring
                } else {
                    border
                };
                let lines = log.lines.iter().enumerate().map(|(n, text)| {
                    div()
                        .id(log_line_id(n))
                        .role(Role::ListItem)
                        .test_support()
                        .aria_label(text.clone())
                        .w_full()
                        .child(text.clone())
                });
                let list = (!log.lines.is_empty()).then(|| {
                    div()
                        .id(LOG_ID)
                        .role(Role::List)
                        .test_support()
                        .aria_label(self.title.clone())
                        .track_focus(&self.focus)
                        .on_key_down(cx.listener(|page, event: &KeyDownEvent, _, cx| {
                            if page.log_key(&event.keystroke.key) {
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }))
                        .w_full()
                        .max_h(LIST_HEIGHT)
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(ring)
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .text_color(foreground)
                        .children(lines)
                });
                panel
                    .child(line(LOG_CAPTION_ID, Role::Paragraph, caption, foreground))
                    .child(line(LOG_NOTE_ID, Role::Paragraph, note, muted))
                    .children(list)
            }
        };
        let close = (!self.reading()).then(|| {
            Button::new(PANEL_CLOSE_ID)
                .label(CLOSE_LABEL)
                .accessibility_label(close_label(&self.title))
                .outline()
                .small()
                .on_click(cx.listener(|_, _, _, cx| {
                    tracing::debug!("the log's Close, on the start page");
                    cx.emit(PageEvent::ClosePanel);
                }))
        });
        panel.child(h_flex().w_full().gap_2().justify_end().children(close))
    }
}

/// `text` as the element `id` of role `role`, named by what it says.
fn line(id: &'static str, role: Role, text: String, color: Hsla) -> impl IntoElement {
    div()
        .id(id)
        .role(role)
        .test_support()
        .aria_label(text.clone())
        .text_sm()
        .text_color(color)
        .child(text)
}
