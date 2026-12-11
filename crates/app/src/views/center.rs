//! The center dock panel: the connection banner, the tab strip, and the
//! content area that reserves the web engine's rectangle and draws the
//! shown tab's chat.

use std::collections::HashMap;

use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{v_flex, ActiveTheme as _, ElementExt as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};

use smithagents_core::ids::AgentId;

use crate::model::Action;
use crate::shell_state::{report_agents_center_bounds, ShellDispatcher, ShellServices};
use crate::theme_adapter::{agent_accent, region_paint, region_token_paint, srgb_to_hsla, Region};
use crate::view_models::{center_rect, tab_title, LeftPaneMode, OPEN_CHAT_FAILED};
use crate::views::agent_bar::{bar_agent, AgentBar};
use crate::views::banner::banner;
use crate::views::chat::ChatView;
use crate::views::tabs::{tab_strip, TabItem, TabStripActions};

/// Element id of the center panel's root.
pub const CENTER_PANEL_ID: &str = "center-panel";
/// Element id of the content area whose bounds go to the web engine.
pub const CONTENT_ID: &str = "center-content";
/// Element id of the hint shown when no tab is open.
pub const EMPTY_HINT_ID: &str = "no-chat-hint";
/// What the center says when no tab is open.
pub const EMPTY_HINT: &str = "No chat open";
/// Element id of the text of the notification for a chat that did not open.
pub const CHAT_NOTICE_ID: &str = "chat-notice";

/// The chat notifications replace each other rather than stack.
struct ChatNotice;

/// Shows that a chat tab did not open: an Error notification titled
/// [`OPEN_CHAT_FAILED`] whose text is a [`Label`] with id [`CHAT_NOTICE_ID`]
/// (readable by assistive technology and tests). A newer one replaces it.
pub(crate) fn notify_tab_failure(text: String, window: &mut Window, cx: &mut App) {
    let text = SharedString::from(text);
    tracing::debug!(%text, "chat notice");
    window.push_notification(
        Notification::new()
            .id::<ChatNotice>()
            .with_type(NotificationType::Error)
            .title(OPEN_CHAT_FAILED)
            .content(move |_, _, cx| {
                Label::new(text.clone())
                    .id(CHAT_NOTICE_ID)
                    .text_sm()
                    .text_color(cx.theme().popover_foreground)
                    .into_any_element()
            }),
        cx,
    );
}

pub struct CenterPanel {
    services: ShellServices,
    focus: FocusHandle,
    /// The chat of each open tab.
    chats: HashMap<AgentId, Entity<ChatView>>,
    /// The bar above an agent's chat; it draws nothing for an agent with no mark and no pull
    /// request offered.
    agent_bar: Entity<AgentBar>,
    /// The bar's agent and offer as the panel last drew them, to tell whether a hosts or
    /// intents change moves the bar.
    drawn_offer: Option<(AgentId, bool)>,
    _subscriptions: Vec<Subscription>,
}

/// The agent the bar is drawn for and whether it offers a pull request.
fn offer_drawn(services: &ShellServices, cx: &App) -> Option<(AgentId, bool)> {
    bar_agent(services, cx).map(|(agent, offered)| (agent.id, offered))
}

impl CenterPanel {
    /// The persisted panel name. Never change it once shipped.
    pub const NAME: &'static str = "Center";

    pub fn new(services: ShellServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe_in(&services.agents, window, |this, _, window, cx| {
                this.follow_tabs(window, cx);
                cx.notify();
            }),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe(&services.chrome, |_, _, cx| cx.notify()),
            // A hosts read or the intents load can start or end the bar's offer with no change
            // of the agents. The intents state also holds the limits, the programs and the
            // settings: lay the center out again only when the shown agent's offer changed.
            cx.observe(&services.hosts, |this, _, cx| {
                this.offer_may_have_changed(cx)
            }),
            cx.observe(&services.intents, |this, _, cx| {
                this.offer_may_have_changed(cx);
            }),
        ];
        let agent_bar = cx.new(|cx| AgentBar::new(services.clone(), cx));
        let mut this = Self {
            services,
            focus: cx.focus_handle(),
            chats: HashMap::new(),
            agent_bar,
            drawn_offer: None,
            _subscriptions: subscriptions,
        };
        this.follow_tabs(window, cx);
        this
    }

    /// The chat of `agent`'s open tab.
    pub fn chat(&self, agent: AgentId) -> Option<&Entity<ChatView>> {
        self.chats.get(&agent)
    }

    /// Keeps one chat for each open tab: a tab opened gets one, and a tab
    /// closed drops its own. A closed tab's box text goes to the chats
    /// domain, which keeps it after the session's unsettled text. This runs
    /// once the tab has left `tabs()`, outside any update of the agents
    /// domain, which the chats domain reads.
    fn follow_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.services.agents.read(cx).tabs().to_vec();
        let closed: Vec<(AgentId, String)> = self
            .chats
            .iter()
            .filter(|(agent, _)| !tabs.contains(agent))
            .map(|(agent, chat)| {
                let text = chat.read(cx).composer().read(cx).value();
                (*agent, text.to_string())
            })
            .collect();
        self.chats.retain(|agent, _| tabs.contains(agent));
        for (agent, text) in closed {
            self.services
                .chats
                .update(cx, |chats, cx| chats.close_tab(agent, text, cx));
        }
        for agent in tabs {
            if !self.chats.contains_key(&agent) {
                let services = self.services.clone();
                let chat = cx.new(|cx| ChatView::new(agent, services, window, cx));
                self.chats.insert(agent, chat);
            }
        }
    }

    fn offer_may_have_changed(&mut self, cx: &mut Context<Self>) {
        if offer_drawn(&self.services, cx) != self.drawn_offer {
            cx.notify();
        }
    }

    fn tab_items(&self, cx: &App) -> Vec<TabItem> {
        let agents_state = self.services.agents.read(cx);
        let native = self.services.appearance.read(cx).native_theme();
        agents_state
            .tabs()
            .iter()
            .filter_map(|id| agents_state.agent(*id))
            .map(|agent| TabItem {
                agent: agent.id,
                title: tab_title(agent).into(),
                accent: native.map(|native| srgb_to_hsla(agent_accent(native, agent.color.h))),
            })
            .collect()
    }

    fn strip_actions(&self) -> TabStripActions {
        let services_open = self.services.clone();
        let services_close = self.services.clone();
        let toggle = self.services.chrome.downgrade();
        TabStripActions {
            activate: Box::new(move |agent, _, cx| {
                ShellDispatcher::dispatch(&services_open, Action::OpenTab(agent), cx);
            }),
            close: Box::new(move |agent, _, cx| {
                ShellDispatcher::dispatch(&services_close, Action::CloseTab(agent), cx);
            }),
            toggle_left_pane: Box::new(move |_, cx| {
                tracing::debug!(source = "strip", "left pane toggle");
                let _ = toggle.update(cx, |chrome, cx| chrome.toggle_left_pane(cx));
            }),
        }
    }
}

impl BasePanel for CenterPanel {
    fn panel_name(&self) -> &'static str {
        Self::NAME
    }

    fn closable(&self, _: &App) -> bool {
        false
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for CenterPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        SharedString::from("Chats")
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }

    /// The panel draws its own chrome (the tab strip).
    fn title_bar(&self, _: &App) -> bool {
        false
    }
}

impl EventEmitter<PanelEvent> for CenterPanel {}

impl Focusable for CenterPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CenterPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn_offer = offer_drawn(&self.services, cx);
        let items = self.tab_items(cx);
        let no_tabs = items.is_empty();
        let banner_vm = self.services.connection.read(cx).banner(cx);
        let active = self.services.agents.read(cx).active_tab();
        let chat = active.and_then(|agent| self.chats.get(&agent)).cloned();
        let left_expanded =
            self.services.chrome.read(cx).left_pane_mode() == LeftPaneMode::Expanded;
        let report = {
            let agents = self.services.agents.downgrade();
            move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                let rect = center_rect(
                    bounds.origin.x.into(),
                    bounds.origin.y.into(),
                    bounds.size.width.into(),
                    bounds.size.height.into(),
                    window.scale_factor(),
                );
                report_agents_center_bounds(&agents, rect, cx);
            }
        };
        let native = self.services.appearance.read(cx).native_theme();
        let (surface, foreground) = region_paint(native, Region::Center, cx);
        let muted = region_token_paint(native, Region::Center, "muted-foreground", cx);

        v_flex()
            .id(CENTER_PANEL_ID)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .bg(surface)
            .text_color(foreground)
            .when_some(banner_vm, |this, vm| this.child(banner(&vm, cx)))
            .child(tab_strip(
                items,
                active,
                left_expanded,
                self.strip_actions(),
                native,
                cx,
            ))
            // Between the strip and the page: the page's rectangle starts under it.
            .child(self.agent_bar.clone())
            .child(
                // Reserved for the web engine, which draws over this rectangle;
                // its bounds are reported on every prepaint that lays it out.
                // The shown tab's chat is drawn in it.
                div()
                    .id(CONTENT_ID)
                    .test_support()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .on_prepaint(report)
                    .when_some(chat, |this, chat| this.child(chat))
                    .when(no_tabs, |this| {
                        this.child(
                            v_flex()
                                .id(EMPTY_HINT_ID)
                                .test_support()
                                .aria_label(EMPTY_HINT)
                                .size_full()
                                .items_center()
                                .justify_center()
                                .text_sm()
                                .text_color(muted)
                                .child(EMPTY_HINT),
                        )
                    }),
            )
    }
}
