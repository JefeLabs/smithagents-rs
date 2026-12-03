//! The "Close agent" context action and its confirmation.
//!
//! The confirmation is a modal dialog whose safe choice is the default: it
//! opens with the focus on Cancel, and Enter, which gpui-base binds to the
//! dialog's `Confirm` (running `on_ok`), dismisses it without closing the
//! agent. Only the "Close agent" button closes. Escape dismisses as usual.
//! It says what stays: an agent's worktree, or, for an agent that works in
//! place in a plain folder, that the folder is not touched.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, IconName, WindowExt as _};
use gpui_kit::{App, Context, ParentElement as _, Styled as _, WeakEntity, Window};
use smithagents_core::agent::Agent;
use smithagents_core::ids::AgentId;

use super::{
    notify_link_error, notify_unreachable, AgentsPane, CANCEL_CLOSE_ID, CLOSE_AGENT_LABEL,
    CLOSE_DESCRIPTION_ID, CLOSE_TITLE_ID, CONFIRM_CLOSE_ID,
};
use crate::link::LinkError;
use crate::view_models::{StatusMessage, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::answered;

const FAILED: &str = "Could not close the agent";
/// What the confirmation says of an agent with a worktree.
const CLOSE_WORKTREE_TEXT: &str =
    "Its chat tab closes and it leaves the list. Its worktree stays on disk.";
/// What it says of an agent that works in place (`Agent::works_in_place`).
const CLOSE_IN_PLACE_TEXT: &str =
    "Its chat tab closes and it leaves the list. The folder is not touched.";

impl AgentsPane {
    /// Sends the close, once per agent while one is in flight, and waits for
    /// it at most the shell's command timeout. The agent leaves the list only
    /// when the daemon's event says it closed.
    fn close_agent(&mut self, id: AgentId, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.contains_key(&id) {
            tracing::debug!(agent = %id, "a close is already in flight");
            return;
        }
        let (close, timeout, name) = {
            let state = self.state.read(cx);
            (
                state
                    .agent_commands()
                    .map(|commands| commands.close_agent(id)),
                state.command_timeout(),
                state
                    .model()
                    .agents()
                    .iter()
                    .find(|agent| agent.id == id)
                    .map(|agent| agent.name.clone()),
            )
        };
        let Some(close) = close else {
            notify_unreachable(FAILED, NOT_CONNECTED_TEXT, window, cx);
            return;
        };
        tracing::debug!(agent = %id, "closing an agent");
        let timer = cx.background_executor().timer(timeout);
        let task = cx.spawn_in(window, async move |this, cx| {
            let answer = answered(close, timer).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_close(id, name, answer, window, cx)
            });
        });
        self.closing.insert(id, task);
    }

    /// `answer` is `None` when the daemon did not answer in time.
    fn finish_close(
        &mut self,
        id: AgentId,
        name: Option<String>,
        answer: Option<Result<(), LinkError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.closing.remove(&id);
        match answer {
            Some(Ok(())) => {
                let text = name.map_or_else(
                    || "Agent closed".to_owned(),
                    |name| format!("Agent {name} closed"),
                );
                self.state.update(cx, |state, cx| {
                    state.set_status(StatusMessage::info(text), cx)
                });
            }
            Some(Err(e)) => {
                tracing::warn!(agent = %id, error = %e.logged(), "cannot close an agent");
                notify_link_error(&self.state, FAILED, &e, window, cx);
            }
            None => {
                tracing::warn!("the daemon did not answer the close of agent {id} in time");
                notify_unreachable(FAILED, DAEMON_SILENT_TEXT, window, cx);
            }
        }
    }

    /// Whether agent `id` works in place in a plain folder, as the model has
    /// it.
    pub(super) fn works_in_place(&self, id: AgentId, cx: &App) -> bool {
        self.state
            .read(cx)
            .model()
            .agent(id)
            .is_some_and(Agent::works_in_place)
    }

    /// The context menu of an agent's row or marker.
    pub(super) fn close_menu(
        &self,
        id: AgentId,
        name: String,
        cx: &Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let pane = cx.entity().downgrade();
        let in_place = self.works_in_place(id, cx);
        move |menu, _, _| {
            let (pane, name) = (pane.clone(), name.clone());
            menu.item(
                PopupMenuItem::new(CLOSE_AGENT_LABEL)
                    .icon(IconName::Close)
                    .on_click(move |_, window, cx| {
                        let (pane, name) = (pane.clone(), name.clone());
                        // After the menu has closed and given focus back, so
                        // the dialog keeps the focus it takes.
                        window.defer(cx, move |window, cx| {
                            confirm_close(pane, id, name, in_place, window, cx)
                        });
                    }),
            )
        }
    }
}

/// Asks before closing an agent: "Close <name>?" with Cancel (focused, and
/// what Enter does) and a danger "Close agent" button, the only way to close.
/// `in_place`: the agent works in place in a plain folder
/// ([`AgentsPane::works_in_place`]).
pub(super) fn confirm_close(
    pane: WeakEntity<AgentsPane>,
    id: AgentId,
    name: String,
    in_place: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let description = if in_place {
        CLOSE_IN_PLACE_TEXT
    } else {
        CLOSE_WORKTREE_TEXT
    };
    let cancel_focus = cx.focus_handle();
    // The builder runs again whenever the dialog layer rebuilds; focus only
    // on the first run, so a rebuild never steals the focus back.
    let first_build = Rc::new(Cell::new(true));
    window.open_alert_dialog(cx, move |alert, window, cx| {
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
