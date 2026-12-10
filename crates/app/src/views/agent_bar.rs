//! The bar above an agent's chat: the agent's marks, **Open pull request…** when a pull
//! request is offered, **Deliver changes** for a container agent, and what the last delivery
//! said.
//!
//! The bar is drawn only for the active tab's agent when that agent has a mark
//! ([`agent_marks`]) or is offered a pull request ([`pull_request_offered`]); the center puts
//! it between the tab strip and the web engine's rectangle, which starts under it. The offer
//! starts and ends with a hosts read or the intents load, so the bar and the center observe
//! both. `Open pull request…` reads the draft (the shell's command timeout) and opens the
//! form; while a draft is read, `Deliver changes` of that agent is held, so no push lands
//! after the form has named the delivery. `Deliver changes` pushes the agent's branch and waits as long
//! as a push may take (`CONTAINER_COMMAND_TIMEOUT`). The answer is kept for this session by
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
use smithagents_core::agent::{Agent, DeliverAnswer, Isolation};
use smithagents_core::hosts::PullRequestDraft;
use smithagents_core::ids::AgentId;

use crate::deliver_vm::{
    can_deliver, delivery_vm, DeliveryVm, DELIVERING_LABEL, DELIVER_FAILED, DELIVER_LABEL,
    OPEN_COMPARE_LABEL, UNCOMMITTED_TEXT,
};
use crate::pull_request_vm::{pull_request_offered, OPEN_PULL_REQUEST_LABEL, PULL_REQUEST_FAILED};
use crate::shell_state::{ConnectionEvent, ShellServices};
use crate::view_models::{
    agent_marks, AgentMark, CONTAINER_COMMAND_TIMEOUT, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT,
};
use crate::views::agents::{notify_link_error_in_one_line, notify_unreachable};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::pull_request_form;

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
/// Element id of `Open pull request…`.
pub const OPEN_PULL_REQUEST_ID: &str = "open-pull-request";

/// Element id of `mark` in the bar.
pub fn agent_bar_mark_id(mark: AgentMark) -> ElementId {
    ElementId::Name(format!("agent-bar-mark-{}", mark.word()).into())
}

/// Whether a pull request is offered for `agent`: its repository's host, its intent and
/// whether the intents are loaded, as [`pull_request_offered`] reads them.
fn offer_of(services: &ShellServices, agent: &Agent, cx: &App) -> bool {
    let intents = services.intents.read(cx);
    let intent = agent.intent_id.and_then(|id| intents.intent(id));
    let hosts = services.hosts.read(cx);
    pull_request_offered(
        agent,
        hosts.host_of(agent.repo_id),
        intent,
        intents.intents_loaded(),
    )
}

/// The active tab's agent when the bar is drawn for it (it has a mark, or a pull request is
/// offered), with whether one is offered. The bar and the center read it.
pub(crate) fn bar_agent(services: &ShellServices, cx: &App) -> Option<(Agent, bool)> {
    let agents = services.agents.read(cx);
    let agent = agents.agent(agents.active_tab()?)?;
    let offered = offer_of(services, agent, cx);
    (offered || !agent_marks(agent).is_empty()).then(|| (agent.clone(), offered))
}

pub struct AgentBar {
    services: ShellServices,
    /// The Deliver in flight, keyed by its agent; the button is disabled while it runs.
    slot: CommandSlot<AgentId>,
    /// The draft being read, keyed by its agent.
    drafting: CommandSlot<AgentId>,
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
            // The offer of a pull request starts and ends with a hosts read or the intents
            // load, with no change of the agents.
            cx.observe(&services.hosts, |_, _, cx| cx.notify()),
            cx.observe(&services.intents, |_, _, cx| cx.notify()),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    // A delivery's or a draft's answer may never come: stop waiting and say so.
                    if matches!(event, ConnectionEvent::Dropped) {
                        this.slot.give_up();
                        this.drafting.give_up();
                        cx.notify();
                    }
                },
            ),
        ];
        Self {
            services,
            slot: CommandSlot::new(),
            drafting: CommandSlot::new(),
            answers: HashMap::new(),
            _subscriptions: subscriptions,
        }
    }

    /// The active tab's agent when the bar is drawn for it, with whether a pull request is
    /// offered.
    fn shown_agent(&self, cx: &App) -> Option<(Agent, bool)> {
        bar_agent(&self.services, cx)
    }

    /// Why a press of `Open pull request…` for `id` sends nothing, as a fixed word. The offer
    /// can end between the last frame and a press; the harness draws a frame before it
    /// delivers a press, so no test reaches this.
    fn press_refused(&self, id: AgentId, cx: &App) -> Option<&'static str> {
        let offered = self
            .services
            .agents
            .read(cx)
            .agent(id)
            .is_some_and(|agent| offer_of(&self.services, agent, cx));
        if !offered {
            Some("not offered")
        } else if self.slot.key() == Some(&id) {
            Some("delivery running")
        } else {
            None
        }
    }

    /// Reads the draft of `id`'s pull request (the shell's command timeout) and opens its form.
    fn open_pull_request(&mut self, id: AgentId, window: &mut Window, cx: &mut Context<Self>) {
        if self.drafting.is_busy() {
            tracing::debug!(agent = %id, "a draft is already being read");
            return;
        }
        if let Some(why) = self.press_refused(id, cx) {
            tracing::debug!(agent = %id, why, "a pull request press was refused");
            return;
        }
        let (draft, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.host_commands()
                    .map(|commands| commands.agent_pull_request_draft(id)),
                conn.command_timeout(),
            )
        };
        let Some(draft) = draft else {
            notify_unreachable(PULL_REQUEST_FAILED, NOT_CONNECTED_TEXT, window, cx);
            return;
        };
        tracing::debug!(agent = %id, "reading an agent's pull request draft");
        self.drafting.spawn_in(
            |this| &mut this.drafting,
            id,
            timeout,
            draft,
            window,
            cx,
            |this, id, outcome, window, cx| this.finish_draft(id, outcome, window, cx),
        );
    }

    fn finish_draft(
        &mut self,
        id: AgentId,
        outcome: CommandOutcome<PullRequestDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(draft) => {
                if self.services.agents.read(cx).agent(id).is_some() {
                    pull_request_form::open(self.services.clone(), draft, window, cx);
                } else {
                    tracing::debug!(agent = %id, "a draft came after its agent closed");
                }
            }
            CommandOutcome::Error(e) => {
                tracing::warn!(agent = %id, error = %e.logged(), "cannot draft an agent's pull request");
                notify_link_error_in_one_line(
                    &self.services.chrome,
                    PULL_REQUEST_FAILED,
                    &e,
                    window,
                    cx,
                );
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!(agent = %id, "the daemon did not answer a pull request draft in time");
                notify_unreachable(PULL_REQUEST_FAILED, DAEMON_SILENT_TEXT, window, cx);
            }
        }
        cx.notify();
    }

    /// Whether a press of `Deliver changes` for `id` may go on. Two presses can land before the
    /// next frame disables the button, and an agent can start a turn between its last frame and
    /// a press: both are checked again here. A draft of this agent being read holds the
    /// delivery back, so no push lands after the form has named it; the harness draws a frame
    /// before it delivers a press, so no test reaches that check.
    fn may_deliver(&self, id: AgentId, cx: &Context<Self>) -> bool {
        if self.slot.is_busy() {
            tracing::debug!(agent = %id, "a deliver is already in flight");
            return false;
        }
        if self.drafting.key() == Some(&id) {
            tracing::debug!(agent = %id, "a deliver was pressed while the agent's draft is read");
            return false;
        }
        let deliverable = self
            .services
            .agents
            .read(cx)
            .agent(id)
            .is_some_and(can_deliver);
        if !deliverable {
            tracing::debug!(agent = %id, "an agent that cannot deliver now was pressed");
        }
        deliverable
    }

    /// Sends `Deliver changes` for `id` and waits for it: as long as a push may take, and no less
    /// than the shell's command timeout.
    fn deliver(&mut self, id: AgentId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_deliver(id, cx) {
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
                notify_link_error_in_one_line(
                    &self.services.chrome,
                    DELIVER_FAILED,
                    &e,
                    window,
                    cx,
                );
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!(agent = %id, "the daemon did not answer a deliver in time");
                notify_unreachable(DELIVER_FAILED, DAEMON_SILENT_TEXT, window, cx);
            }
        }
        cx.notify();
    }

    /// `Open pull request…`: off while any draft is read or a delivery of this agent runs
    /// (so the delivery the form names is not about to change), loading while its own draft
    /// is read.
    fn open_pull_request_button(&self, agent: &Agent, cx: &Context<Self>) -> Button {
        let id = agent.id;
        Button::new(OPEN_PULL_REQUEST_ID)
            .label(OPEN_PULL_REQUEST_LABEL)
            .outline()
            .small()
            .loading(self.drafting.key() == Some(&id))
            .disabled(self.drafting.is_busy() || self.slot.key() == Some(&id))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_pull_request(id, window, cx);
            }))
    }

    /// `Deliver changes`: every container agent shows it; it can be pressed while the agent is
    /// idle or done, nothing is in flight and no draft of this agent is read.
    fn deliver_button(&self, agent: &Agent, cx: &Context<Self>) -> Button {
        let delivering = self.slot.key() == Some(&agent.id);
        let id = agent.id;
        Button::new(DELIVER_ID)
            .label(if delivering {
                DELIVERING_LABEL
            } else {
                DELIVER_LABEL
            })
            .outline()
            .small()
            .loading(delivering)
            .disabled(
                self.slot.is_busy() || !can_deliver(agent) || self.drafting.key() == Some(&id),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.deliver(id, window, cx)))
    }

    /// The row of marks, `Open pull request…` when `offered`, and `Deliver changes` for a
    /// container agent.
    fn top_row(&self, agent: &Agent, offered: bool, cx: &Context<Self>) -> impl IntoElement {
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
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .when(offered, |this| {
                        this.child(self.open_pull_request_button(agent, cx))
                    })
                    .when(agent.isolation == Isolation::Container, |this| {
                        this.child(self.deliver_button(agent, cx))
                    }),
            )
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
        let Some((agent, offered)) = self.shown_agent(cx) else {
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
            .child(self.top_row(&agent, offered, cx))
            .when_some(delivery, |this, vm| this.child(self.delivery_lines(vm, cx)))
            .into_any_element()
    }
}
