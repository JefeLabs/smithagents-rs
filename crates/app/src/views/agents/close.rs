//! The "Close agent" context action and its confirmations.
//!
//! The confirmation is a modal dialog whose safe choice is the default: it
//! opens with the focus on Cancel, and Enter, which gpui-base binds to the
//! dialog's `Confirm` (running `on_ok`), dismisses it without closing the
//! agent. Only the "Close agent" button closes. Escape dismisses as usual.
//! It says what happens to the agent's work: an agent's worktree stays, the
//! folder of an agent that works in place is not touched, and a container's
//! work is removed ([`close_description`]).
//!
//! A container agent that holds work nobody delivered is refused by the
//! daemon (`undelivered_work`). That refusal is not a notice but a second
//! question, with the daemon's own sentence: it opens with the focus on
//! Cancel as well, and only its danger button, "Close and discard", sends the
//! close that throws the work away. Every other refusal stays a notice.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, IconName, WindowExt as _};
use gpui_kit::{App, Context, ParentElement as _, Styled as _, WeakEntity, Window};
use smithagents_core::ids::AgentId;

use super::{
    notify_link_error, notify_unreachable, AgentsPane, CANCEL_CLOSE_ID, CANCEL_DISCARD_ID,
    CLOSE_AGENT_LABEL, CLOSE_DESCRIPTION_ID, CLOSE_TITLE_ID, CONFIRM_CLOSE_ID, CONFIRM_DISCARD_ID,
    DISCARD_DESCRIPTION_ID, DISCARD_TITLE_ID,
};
use crate::view_models::{
    close_description, command_error_text, discard_title, is_undelivered_work, StatusMessage,
    CLOSE_AND_DISCARD_LABEL, CLOSE_WORKTREE_TEXT, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT,
};
use crate::views::command_slot::CommandOutcome;

const FAILED: &str = "Could not close the agent";

impl AgentsPane {
    /// Sends the close, once per agent while one is in flight, and waits for
    /// it at most the shell's command timeout. The agent leaves the list only
    /// when the daemon's event says it closed.
    fn close_agent(&mut self, id: AgentId, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .services
            .agents
            .read(cx)
            .agent(id)
            .map(|agent| agent.name.clone());
        self.send_close(id, name, false, window, cx);
    }

    /// The close that throws a container agent's undelivered work away,
    /// through the same slot as [`Self::close_agent`].
    fn discard_and_close(
        &mut self,
        id: AgentId,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send_close(id, name, true, window, cx);
    }

    fn send_close(
        &mut self,
        id: AgentId,
        name: Option<String>,
        discard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing.contains_key(&id) {
            tracing::debug!(agent = %id, "a close is already in flight");
            return;
        }
        let (close, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.agent_commands().map(|commands| {
                    if discard {
                        commands.close_agent_discarding(id)
                    } else {
                        commands.close_agent(id)
                    }
                }),
                conn.command_timeout(),
            )
        };
        let Some(close) = close else {
            notify_unreachable(FAILED, NOT_CONNECTED_TEXT, window, cx);
            return;
        };
        tracing::debug!(agent = %id, discard, "closing an agent");
        self.closing.spawn_in(
            |this| &mut this.closing,
            id,
            timeout,
            close,
            window,
            cx,
            move |this, id, outcome, window, cx| {
                this.finish_close(id, name, discard, outcome, window, cx);
            },
        );
    }

    /// Ends a close. A refusal for undelivered work asks the second question,
    /// but only for a close that did not already discard: a discarding close
    /// that is refused so shows its refusal as any other, and asks nothing.
    fn finish_close(
        &mut self,
        id: AgentId,
        name: Option<String>,
        discarded: bool,
        outcome: CommandOutcome<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(()) => {
                let text = name.map_or_else(
                    || "Agent closed".to_owned(),
                    |name| format!("Agent {name} closed"),
                );
                self.services.chrome.update(cx, |chrome, cx| {
                    chrome.set_status(StatusMessage::info(text), false, cx);
                });
            }
            CommandOutcome::Error(e) if !discarded && is_undelivered_work(&e) => {
                tracing::info!(agent = %id, error = %e.logged(), "a close asks whether to discard");
                let pane = cx.entity().downgrade();
                let sentence = command_error_text(&e);
                window.defer(cx, move |window, cx| {
                    confirm_discard(pane, id, name, sentence, window, cx);
                });
            }
            CommandOutcome::Error(e) => {
                tracing::warn!(agent = %id, error = %e.logged(), "cannot close an agent");
                notify_link_error(&self.services.chrome, FAILED, &e, window, cx);
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!("the daemon did not answer the close of agent {id} in time");
                notify_unreachable(FAILED, DAEMON_SILENT_TEXT, window, cx);
            }
        }
    }

    /// The context menu of an agent's row or marker.
    pub(super) fn close_menu(
        &self,
        id: AgentId,
        name: String,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let pane = cx.entity().downgrade();
        let description = self.close_text(id, cx);
        move |menu, window, cx| {
            crate::views::overlay::occlude_popup_menu(window, cx);
            let (pane, name) = (pane.clone(), name.clone());
            menu.item(
                PopupMenuItem::new(CLOSE_AGENT_LABEL)
                    .icon(IconName::Close)
                    .on_click(move |_, window, cx| {
                        let (pane, name) = (pane.clone(), name.clone());
                        // After the menu has closed and given focus back, so
                        // the dialog keeps the focus it takes.
                        window.defer(cx, move |window, cx| {
                            confirm_close(pane, id, name, description, window, cx)
                        });
                    }),
            )
        }
    }

    /// What closing agent `id` does, as the model has the agent: the close
    /// question's text ([`close_description`]). An agent the model no longer
    /// holds reads as a worktree agent, the common case: the menu that asks
    /// is built from a row the model drew, so the fallback only covers an
    /// agent that closed in between, whose question the daemon then refuses
    /// as unknown whatever the text said.
    pub(super) fn close_text(&self, id: AgentId, cx: &App) -> &'static str {
        self.services
            .agents
            .read(cx)
            .agent(id)
            .map_or(CLOSE_WORKTREE_TEXT, close_description)
    }
}

/// Asks before closing an agent: "Close <name>?" with Cancel (focused, and
/// what Enter does) and a danger "Close agent" button, the only way to close.
/// `description` says what closing does to the agent's work
/// ([`close_description`]).
pub(super) fn confirm_close(
    pane: WeakEntity<AgentsPane>,
    id: AgentId,
    name: String,
    description: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    let cancel_focus = cx.focus_handle();
    // The builder runs again whenever the dialog layer rebuilds; focus only
    // on the first run, so a rebuild never steals the focus back.
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_alert_dialog(window, cx, move |alert, window, cx| {
        if first_build.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let pane = pane.clone();
        alert
            .title(
                Label::new(format!("Close {name}?"))
                    .id(CLOSE_TITLE_ID)
                    .text_color(cx.theme().popover_foreground),
            )
            .description(
                Label::new(description)
                    .id(CLOSE_DESCRIPTION_ID)
                    .text_color(cx.theme().muted_foreground),
            )
            // Enter dispatches the dialog's `Confirm`, which runs this: here it
            // dismisses, like Cancel. Returning `true` closes the dialog.
            .on_ok(|_, _, _| true)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new(CANCEL_CLOSE_ID)
                            .label("Cancel")
                            .outline()
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new(CONFIRM_CLOSE_ID)
                            .label(CLOSE_AGENT_LABEL)
                            .danger()
                            .on_click(move |_, window, cx| {
                                let _ =
                                    pane.update(cx, |pane, cx| pane.close_agent(id, window, cx));
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

/// The second question, after the daemon refused a close because the agent's
/// container holds work that was not delivered: "Discard the work of <name>?"
/// with the daemon's `sentence` as its text, Cancel focused (and what Enter
/// does) and a danger "Close and discard" button, the only way to discard.
fn confirm_discard(
    pane: WeakEntity<AgentsPane>,
    id: AgentId,
    name: Option<String>,
    sentence: String,
    window: &mut Window,
    cx: &mut App,
) {
    let title = discard_title(name.as_deref());
    let cancel_focus = cx.focus_handle();
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_alert_dialog(window, cx, move |alert, window, cx| {
        if first_build.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let (pane, name) = (pane.clone(), name.clone());
        alert
            .title(
                Label::new(title.clone())
                    .id(DISCARD_TITLE_ID)
                    .text_color(cx.theme().popover_foreground),
            )
            .description(
                Label::new(sentence.clone())
                    .id(DISCARD_DESCRIPTION_ID)
                    .text_color(cx.theme().muted_foreground),
            )
            .on_ok(|_, _, _| true)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new(CANCEL_DISCARD_ID)
                            .label("Cancel")
                            .outline()
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new(CONFIRM_DISCARD_ID)
                            .label(CLOSE_AND_DISCARD_LABEL)
                            .danger()
                            .on_click(move |_, window, cx| {
                                let name = name.clone();
                                let _ = pane.update(cx, |pane, cx| {
                                    pane.discard_and_close(id, name, window, cx)
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}
