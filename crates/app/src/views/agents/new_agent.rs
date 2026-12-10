//! The New agent button and its flow: the plan for the repositories there
//! are, the picker, the create in flight, and selecting the created agent.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::NotificationType;
use gpui_kit::component::{
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window,
};
use smithagents_core::agent::{Agent, Isolation};
use smithagents_core::ids::{AgentId, RepoId};

use super::{
    notify, notify_link_error_in_one_line, notify_unreachable, repo_choice_id, AgentsPane,
    AwaitedAgent, Paint, NEW_AGENT_ID, NEW_AGENT_LABEL,
};
use crate::model::Action;
use crate::view_models::{
    create_wait, isolation_offer, new_agent_plan_offering, NewAgentEntryVm, NewAgentPlan,
    SettingsSection, StatusMessage, DAEMON_SILENT_TEXT, NEED_REPO_TEXT, NOT_CONNECTED_TEXT,
};
use crate::views::command_slot::CommandOutcome;

impl AgentsPane {
    /// The New agent button's click when it is not a picker: follows the plan
    /// for the repositories there are now.
    fn on_new_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating() {
            return;
        }
        let offer = self.isolation_offered(cx);
        let plan = {
            let agents_state = self.services.agents.read(cx);
            new_agent_plan_offering(agents_state.repos(), agents_state.last_repo_id(), offer)
        };
        tracing::debug!(?plan, "new agent");
        match plan {
            NewAgentPlan::NeedRepo => {
                // Settings opens on Source repositories with its path field
                // focused.
                self.services.chrome.update(cx, |chrome, cx| {
                    chrome.request_settings_focus(SettingsSection::Repositories, cx)
                });
                notify(NotificationType::Info, None, NEED_REPO_TEXT, window, cx);
            }
            NewAgentPlan::Create(repo) => self.start_create(repo, None, window, cx),
            // Repositories arrived since the last frame: the next frame draws
            // the picker.
            NewAgentPlan::Pick { .. } => cx.notify(),
        }
    }

    /// The isolation New agent offers beside the runtime's default, from the
    /// defaults and the container engine's state as the app holds them now.
    pub(super) fn isolation_offered(&self, cx: &App) -> Option<Isolation> {
        let intents = self.services.intents.read(cx);
        let container_agent_open = self
            .services
            .agents
            .read(cx)
            .agents()
            .into_iter()
            .any(|agent| agent.isolation == Isolation::Container);
        isolation_offer(
            intents.agent_defaults(),
            intents.programs().map(|status| &status.container_engine),
            container_agent_open,
        )
    }

    /// A picker entry chosen: its repository remembered, then created in with
    /// the entry's isolation.
    fn pick_repo(
        &mut self,
        repo: RepoId,
        isolation: Option<Isolation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.services
            .agents
            .update(cx, |agents, _| agents.set_last_repo_id(repo));
        self.start_create(repo, isolation, window, cx);
    }

    /// Sends the create and waits for it: as long as a container's clone may
    /// take when the agent will be in a container, else at most the shell's
    /// command timeout. Cancelling or giving up drops the wait.
    fn start_create(
        &mut self,
        repo: RepoId,
        isolation: Option<Isolation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.creating() {
            tracing::debug!("a create is already in flight");
            return;
        }
        let has_source_control = self
            .services
            .agents
            .read(cx)
            .repos()
            .iter()
            .any(|r| r.id == repo && r.source_control.is_some());
        let (create, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.agent_commands()
                    .map(|commands| commands.create_agent(repo, isolation)),
                create_wait(
                    isolation,
                    has_source_control,
                    self.services.intents.read(cx).agent_defaults(),
                    conn.command_timeout(),
                ),
            )
        };
        let selected_before = self.services.agents.read(cx).selected();
        let Some(create) = create else {
            notify_unreachable("Could not create the agent", NOT_CONNECTED_TEXT, window, cx);
            return;
        };
        tracing::debug!(%repo, "creating an agent");
        self.create_slot.spawn_in(
            |this| &mut this.create_slot,
            (),
            timeout,
            create,
            window,
            cx,
            move |this, _, outcome, window, cx| {
                this.finish_create(outcome, selected_before, window, cx);
            },
        );
    }

    fn finish_create(
        &mut self,
        outcome: CommandOutcome<Agent>,
        selected_before: Option<AgentId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!("the daemon did not answer a create in time");
                notify_unreachable("Could not create the agent", DAEMON_SILENT_TEXT, window, cx);
            }
            CommandOutcome::Answered(agent) => {
                tracing::debug!(agent = %agent.id, "agent created");
                let text = format!("Agent {} created", agent.name);
                self.services.chrome.update(cx, |chrome, cx| {
                    chrome.set_status(StatusMessage::info(text), false, cx);
                });
                self.awaiting = Some(AwaitedAgent {
                    id: agent.id,
                    selected_before,
                });
                self.open_awaited(cx);
            }
            CommandOutcome::Error(e) => {
                tracing::warn!(error = %e.logged(), "cannot create an agent");
                notify_link_error_in_one_line(
                    &self.services.chrome,
                    "Could not create the agent",
                    &e,
                    window,
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Opens the created agent's tab once the model has the agent, unless the
    /// user selected another agent since the create started.
    pub(super) fn open_awaited(&mut self, cx: &mut Context<Self>) {
        let Some(awaited) = self.awaiting else {
            return;
        };
        let untouched = {
            let agents_state = self.services.agents.read(cx);
            if !agents_state.has_agent(awaited.id) {
                return;
            }
            agents_state.selected() == awaited.selected_before
        };
        self.awaiting = None;
        if untouched {
            self.dispatch(Action::OpenTab(awaited.id), cx);
        }
    }

    pub(super) fn new_agent_button(
        &self,
        compact: bool,
        repos_plan: (NewAgentPlan, Vec<NewAgentEntryVm>),
        paint: &Paint,
        cx: &Context<Self>,
    ) -> AnyElement {
        let button = Button::new(NEW_AGENT_ID)
            .icon(Icon::new(IconName::Plus).text_color(paint.foreground))
            .ghost()
            .small()
            .track_focus(&self.new_agent_focus)
            .text_color(paint.foreground)
            .accessibility_label(NEW_AGENT_LABEL)
            .map(|button| {
                if compact {
                    button.tooltip(NEW_AGENT_LABEL)
                } else {
                    button.label(NEW_AGENT_LABEL)
                }
            })
            .loading(self.creating())
            .disabled(self.creating());
        match repos_plan {
            (NewAgentPlan::Pick { .. }, choices) if !self.creating() => {
                let pane = cx.entity().downgrade();
                crate::views::overlay::dropdown_menu(button, move |menu, _, cx| {
                    picker_menu(menu, &choices, &pane, cx)
                })
                .into_any_element()
            }
            _ => button
                .on_click(cx.listener(|this, _, window, cx| this.on_new_agent(window, cx)))
                .into_any_element(),
        }
    }
}

/// The picker: one entry per repository, and a second after each repository with
/// source control when the other isolation is offered; the folder's name (and
/// the isolation) over its full path, the preselected one first and checked.
fn picker_menu(
    mut menu: PopupMenu,
    entries: &[NewAgentEntryVm],
    pane: &WeakEntity<AgentsPane>,
    cx: &App,
) -> PopupMenu {
    let muted = cx.theme().muted_foreground;
    menu = menu.label("New agent in").max_w(px(420.));
    for (ix, choice) in entries.iter().enumerate() {
        let (title, path, repo, isolation) = (
            choice.title.clone(),
            choice.path.clone(),
            choice.repo,
            choice.isolation,
        );
        let pane = pane.clone();
        menu = menu.item(
            // gpui-component gives an element item's menu-item node no name
            // (`PopupMenuItem::a11y_label` is `None` for it), so the entry
            // carries its own named node; its two lines are plain text, so a
            // screen reader does not read them a second time.
            PopupMenuItem::element(move |_, _| {
                v_flex()
                    .id(repo_choice_id(ix))
                    .role(Role::Group)
                    .test_support()
                    .aria_label(format!("{title}, {path}"))
                    .min_w_0()
                    .py_0p5()
                    .child(div().text_sm().child(title.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .truncate()
                            .child(path.clone()),
                    )
            })
            .checked(choice.preselected)
            .on_click(move |_, window, cx| {
                let _ = pane.update(cx, |pane, cx| pane.pick_repo(repo, isolation, window, cx));
            }),
        );
    }
    menu
}
