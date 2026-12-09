//! The bar above a container agent's chat: the agent's marks, **Deliver changes**, and what
//! the last delivery said.
//!
//! The bar is drawn only for the active tab's agent when that agent has a mark
//! ([`agent_marks`]); the center puts it between the tab strip and the web engine's
//! rectangle, which starts under it. Deliver pushes the agent's branch and waits as long as a
//! push may take (`CONTAINER_COMMAND_TIMEOUT`). The answer is kept for this session by
//! agent, so the line, the compare page and the note about uncommitted changes stay while
//! the agent's tab is open; an agent the app did not deliver from shows its stored delivery
//! (no link, no note).

use std::collections::HashMap;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, TestSupportExt as _, Window,
};
use smithagents_core::agent::{Agent, DeliverAnswer};
use smithagents_core::ids::AgentId;

use crate::deliver_vm::{
    can_deliver, delivery_vm, DeliveryVm, DELIVERING_LABEL, DELIVER_FAILED, DELIVER_LABEL,
    OPEN_COMPARE_LABEL, UNCOMMITTED_TEXT,
};
use crate::shell_state::{ConnectionEvent, ShellServices};
use crate::view_models::{
    agent_marks, AgentMark, CONTAINER_COMMAND_TIMEOUT, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT,
};
use crate::views::agents::{notify_link_error, notify_unreachable};
use crate::views::command_slot::{CommandOutcome, CommandSlot};

/// Element id of the bar.
pub const AGENT_BAR_ID: &str = "agent-bar";
/// Element id of the Deliver button.
pub const DELIVER_ID: &str = "deliver-changes";
/// Element id of the line that says what was delivered.
pub const DELIVERED_LINE_ID: &str = "delivered-line";
/// Element id of the note about changes left behind.
pub const UNCOMMITTED_LINE_ID: &str = "uncommitted-line";
/// Element id of the compare page's button.
pub const OPEN_COMPARE_ID: &str = "open-compare-page";

/// Element id of `mark` in the bar.
pub fn agent_bar_mark_id(mark: AgentMark) -> ElementId {
    ElementId::Name(format!("agent-bar-mark-{}", mark.word()).into())
}

pub struct AgentBar {
    services: ShellServices,
    /// The Deliver in flight, keyed by its agent; the button is disabled while it runs.
    slot: CommandSlot<AgentId>,
    /// The last answer of this session for each agent.
    answers: HashMap<AgentId, DeliverAnswer>,
    _subscriptions: Vec<Subscription>,
}

impl AgentBar {
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&services.agents, |this, agents, cx| {
                // What a closed agent delivered is not kept: its id may come back.
                this.answers
                    .retain(|id, _| agents.read(cx).agent(*id).is_some());
                cx.notify();
            }),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    // A Deliver's answer may never come: stop waiting and say so.
                    if matches!(event, ConnectionEvent::Dropped) {
                        this.slot.give_up();
                        cx.notify();
                    }
                },
            ),
        ];
        Self {
            services,
            slot: CommandSlot::new(),
            answers: HashMap::new(),
            _subscriptions: subscriptions,
        }
    }

    /// The active tab's agent, when it has a mark.
    fn marked_agent(&self, cx: &App) -> Option<Agent> {
        let agents = self.services.agents.read(cx);
        let agent = agents.agent(agents.active_tab()?)?;
        (!agent_marks(agent).is_empty()).then(|| agent.clone())
    }

    /// Sends the Deliver of `id` and waits for it: as long as a push may take, and no less
    /// than the shell's command timeout.
    fn deliver(&mut self, id: AgentId, window: &mut Window, cx: &mut Context<Self>) {
        // Two presses can land before the next frame disables the button, and an agent can start
        // a turn between its last frame and a press: both are checked again here.
        if self.slot.is_busy() {
            tracing::debug!(agent = %id, "a deliver is already in flight");
            return;
        }
        let deliverable = self
            .services
            .agents
            .read(cx)
            .agent(id)
            .is_some_and(can_deliver);
        if !deliverable {
            tracing::debug!(agent = %id, "an agent that cannot deliver now was pressed");
            return;
        }
        let (deliver, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.agent_commands()
                    .map(|commands| commands.deliver_agent(id)),
                CONTAINER_COMMAND_TIMEOUT.max(conn.command_timeout()),
            )
        };
        let Some(deliver) = deliver else {
            notify_unreachable(DELIVER_FAILED, NOT_CONNECTED_TEXT, window, cx);
            return;
        };
        tracing::debug!(agent = %id, "delivering an agent");
        self.slot.spawn_in(
            |this| &mut this.slot,
            id,
            timeout,
            deliver,
            window,
            cx,
            |this, id, outcome, window, cx| this.finish_deliver(id, outcome, window, cx),
        );
    }

    fn finish_deliver(
        &mut self,
        id: AgentId,
        outcome: CommandOutcome<DeliverAnswer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(answer) => {
                tracing::debug!(agent = %id, uncommitted = answer.uncommitted, "agent delivered");
                self.answers.insert(id, answer);
            }
            CommandOutcome::Error(e) => {
                tracing::warn!(agent = %id, error = %e.logged(), "cannot deliver an agent");
                notify_link_error(&self.services.chrome, DELIVER_FAILED, &e, window, cx);
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!(agent = %id, "the daemon did not answer a deliver in time");
                notify_unreachable(DELIVER_FAILED, DAEMON_SILENT_TEXT, window, cx);
            }
        }
        cx.notify();
    }

    /// The row of marks and the Deliver button.
    fn top_row(&self, agent: &Agent, cx: &Context<Self>) -> impl IntoElement {
        let delivering = self.slot.key() == Some(&agent.id);
        let id = agent.id;
        // Every container agent shows it; it can be pressed while the agent is idle or done
        // and nothing is in flight.
        let deliver = Button::new(DELIVER_ID)
            .label(if delivering {
                DELIVERING_LABEL
            } else {
                DELIVER_LABEL
            })
            .outline()
            .small()
            .loading(delivering)
            .disabled(self.slot.is_busy() || !can_deliver(agent))
            .on_click(cx.listener(move |this, _, window, cx| this.deliver(id, window, cx)));
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .children(agent_marks(agent).into_iter().map(move |mark| {
                        div()
                            .id(agent_bar_mark_id(mark))
                            .test_support()
                            .px_1p5()
                            .rounded_sm()
                            .border_1()
                            .border_color(border)
                            .child(Label::new(mark.label()).text_xs().text_color(muted))
                    })),
            )
            .child(deliver)
    }

    /// What the last delivery said, under the top row.
    fn delivery_lines(&self, vm: DeliveryVm, cx: &Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let DeliveryVm {
            line,
            compare,
            uncommitted,
        } = vm;
        v_flex()
            .w_full()
            .gap_0p5()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id(DELIVERED_LINE_ID)
                            .test_support()
                            .min_w_0()
                            .child(Label::new(line).text_xs().text_color(muted)),
                    )
                    .when_some(compare, |this, url| {
                        this.child(
                            Button::new(OPEN_COMPARE_ID)
                                .label(OPEN_COMPARE_LABEL)
                                .ghost()
                                .small()
                                .on_click(move |_, _, cx| {
                                    tracing::debug!("opening a compare page");
                                    cx.open_url(&url);
                                }),
                        )
                    }),
            )
            .when(uncommitted, |this| {
                this.child(
                    div()
                        .id(UNCOMMITTED_LINE_ID)
                        .test_support()
                        .child(Label::new(UNCOMMITTED_TEXT).text_xs().text_color(muted)),
                )
            })
    }
}

impl Render for AgentBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(agent) = self.marked_agent(cx) else {
            return div().into_any_element();
        };
        let delivery = delivery_vm(&agent, self.answers.get(&agent.id));
        v_flex()
            .id(AGENT_BAR_ID)
            .test_support()
            .flex_none()
            .w_full()
            .gap_1()
            .px_3()
            .py_1p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(self.top_row(&agent, cx))
            .when_some(delivery, |this, vm| this.child(self.delivery_lines(vm, cx)))
            .into_any_element()
    }
}
