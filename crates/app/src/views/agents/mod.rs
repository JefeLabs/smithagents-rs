//! The agents pane: the left pane's content, in both of its modes.
//!
//! - **Expanded:** a header with the title and a New agent button, then one
//!   row per agent: a left accent bar in the agent's color; on its first line
//!   the status dot, the name (always shown, truncated only if it must be) and
//!   the marks; on its second, starting under the name, the title of the
//!   agent's intent, else the state's words, on one line cut to the row.
//! - **Compact** (the fixed 56 px strip, about 55 px of content): an icon-only
//!   New agent button, then one marker per agent: the agent's color with its
//!   initial on it, and its status dot. The accessibility label carries
//!   "<name>, <state>", then the marks and the intent's title, so the color
//!   is never the only identifier and colliding initials (Mercury, Mars) are
//!   told apart.
//!
//! In both modes the pointer resting on a row or a marker shows the agent's
//! card ([`AGENT_CARD_ID`], [`agent_card`]) after the kit's tooltip delay,
//! and leaving hides it: the intent's title and its description as plain
//! text (the agent's line first, with its state's words), else the name,
//! then the description or the state's words; a divider; then the runtime,
//! program, model, thinking and folder. Its width is fixed, so a long text
//! wraps or is cut and never widens it. It is built when it shows, from the
//! agents, the intents and the runtime shown.
//!
//! The status dot's shape is a second cue next to its color ([`state_dot`]):
//! idle is a hollow ring, quiet is the working dot dimmed.
//!
//! In both modes a click opens the agent's chat tab (or makes it the active
//! one). On the focused row or marker (listbox keys), Space selects and Enter
//! opens; Up and Down move the selection, the keyboard focus and the scroll
//! position with it. The context menu's "Close agent", or Backspace or Delete
//! on the focused row or marker (gpui-component's context menu opens only on
//! a right click), asks first; the confirmation's default (Enter) is Cancel.
//! A row and a marker of the same agent share one focus handle, so switching
//! modes keeps the focus. When the focused agent leaves the list, the focus
//! moves to the row below it (else above), or to the New agent button when
//! none is left, so the list keys keep working.
//!
//! The New agent button follows [`new_agent_plan_offering`]: with no repository it
//! shows the Settings view and a hint; with one it creates right away; with
//! several it opens a menu of them (the preselected one first and checked),
//! and so does one with source control when the other isolation is offered
//! (`<name> in a container` or `<name> in a worktree`).
//! A create in flight disables the button. Agents are never inserted here: a
//! created agent arrives through the daemon's events and is selected when it
//! appears, unless the user selected another agent meanwhile. A failed
//! command shows a transient notification with the daemon's message. A
//! command the daemon does not answer within the shell's command timeout, or
//! that is still waiting when the connection drops, is given up with "The
//! daemon did not answer", so the button never stays disabled.
//!
//! Every color comes from the theme: the region's surface and foreground
//! ([`region_paint`]), the status and selection tokens as the pane reads
//! them ([`region_token_paint`]: the selected row is the Selected row part)
//! and the agent accent ([`agent_accent`]).

mod close;
mod new_agent;

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::label::Label;
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rems, AnyView, App, ClickEvent, Context, Div, ElementId, Entity, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyBinding, KeyboardButton,
    KeyboardClickEvent, ParentElement as _, Pixels, Render, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use smithagents_core::ids::AgentId;
use smithagents_theme::native::NativeTheme;

use crate::agent_card_vm::{agent_card, AgentCardVm};
use crate::link::LinkError;
use crate::model::Action;
use crate::shell_state::{
    ChromeState, ConnectionEvent, IntentsState, ShellDispatcher, ShellServices,
    WorkspaceAgentsState, WorkspaceMeta,
};
use crate::theme_adapter::{
    agent_accent, initial_text_color, region_paint, region_token_paint, srgb_to_hsla, Region,
};
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{
    agent_rows_from, close_description, command_error_text, new_agent_entries,
    new_agent_plan_offering, state_dot, AgentMark, AgentRowVm, DotStyle, LeftPaneMode,
    NewAgentPlan, StatusMessage,
};
use crate::views::command_slot::{CommandMap, CommandSlot};
use crate::workspace_vm::{runtime_shown_name, THIS_COMPUTER};

gpui_kit::actions!(
    smithagents_agents,
    [
        /// Select the agent above the selected one (the last if none is), and
        /// move the keyboard focus to it.
        SelectPreviousAgent,
        /// Select the agent below the selected one (the first if none is), and
        /// move the keyboard focus to it.
        SelectNextAgent,
        /// Ask to close the agent whose row or marker has the keyboard focus.
        CloseFocusedAgent,
    ]
);

/// Key context of the pane, for its key bindings.
pub const KEY_CONTEXT: &str = "AgentsPane";
/// Element id of the pane's root, which holds the pane's focus in both modes.
pub const LEFT_PANE_CONTENT_ID: &str = "agents-pane";
/// Element id of the "Agents" title (expanded only).
pub const EXPANDED_TITLE_ID: &str = "agents-title";
/// Element id of the New agent button, in both modes.
pub const NEW_AGENT_ID: &str = "new-agent";
/// Element id of the list of rows or markers.
pub const AGENT_LIST_ID: &str = "agent-list";
/// Element id of the hint shown when there is no agent (expanded only).
pub const AGENTS_EMPTY_ID: &str = "agents-empty";
/// Element id of a row's accent bar, inside the row.
pub const ACCENT_BAR_ID: &str = "accent";
/// Element id of a marker's color square, inside the marker.
pub const SWATCH_ID: &str = "swatch";
/// Element id of a row's or a marker's status dot, inside it.
pub const STATUS_DOT_ID: &str = "status";
/// Element id of a row's second line, inside the row.
pub const ROW_DETAIL_ID: &str = "detail";
/// Element id of the card that shows while the pointer rests on a row or a
/// marker.
pub const AGENT_CARD_ID: &str = "agent-card";
/// Element id of the text of the pane's notification.
pub const NOTICE_ID: &str = "agents-notice";

/// The New agent button's words (its label when expanded, its tooltip and
/// accessible name always).
pub const NEW_AGENT_LABEL: &str = "New agent";
/// The context action's words, and the confirmation's close button.
pub const CLOSE_AGENT_LABEL: &str = "Close agent";
/// Element id of the confirmation's title ("Close <name>?").
pub const CLOSE_TITLE_ID: &str = "close-agent-title";
/// Element id of the confirmation's text (what stays on disk).
pub const CLOSE_DESCRIPTION_ID: &str = "close-agent-description";
/// Element id of the confirmation's Cancel button (focused when it opens).
pub const CANCEL_CLOSE_ID: &str = "cancel-close-agent";
/// Element id of the confirmation's "Close agent" button.
pub const CONFIRM_CLOSE_ID: &str = "confirm-close-agent";
/// Element id of the second question's title ("Discard the work of <name>?").
pub const DISCARD_TITLE_ID: &str = "discard-title";
/// Element id of the second question's text (the daemon's sentence).
pub const DISCARD_DESCRIPTION_ID: &str = "discard-description";
/// Element id of the second question's Cancel button (focused when it opens).
pub const CANCEL_DISCARD_ID: &str = "cancel-discard";
/// Element id of the second question's "Close and discard" button.
pub const CONFIRM_DISCARD_ID: &str = "confirm-discard";
/// What the expanded pane says when there is no agent.
pub const NO_AGENTS_TEXT: &str = "No agents yet";

/// The least height of an expanded row, in rems: its two lines of text (a
/// `Label` line is 1.25 rem), 40 px at 100%. The row grows with its content,
/// so the text scale never makes rows overlap.
const ROW_MIN_HEIGHT_REMS: f32 = 2.5;
const ACCENT_BAR_WIDTH: f32 = 3.;
const ROW_DOT: f32 = 8.;
/// A compact marker's box: a 2 px selection ring, 2 px of space, then the
/// 32 px color square.
const MARKER_SIZE: f32 = 40.;
const MARKER_INSET: f32 = 2.;
/// A marker's status dot, including its 2 px ring in the pane's surface color
/// that sets it off from the agent color.
const MARKER_DOT: f32 = 12.;
const MARKER_DOT_GAP: f32 = 2.;
/// The opacity of a dimmed (quiet) dot.
const DIMMED: f32 = 0.5;
/// The agent card's width, in rems.
const CARD_WIDTH_REMS: f32 = 20.;
/// The most lines the card's heading takes, then "…".
const CARD_HEADING_LINES: usize = 2;
/// The most lines the card's body takes, then "…".
const CARD_BODY_LINES: usize = 4;
/// The width of the card's label column, in rems.
const CARD_LABEL_REMS: f32 = 4.5;

/// Registers the pane's key bindings: Up and Down move the selection;
/// Backspace and Delete ask to close the focused agent. Enter and Space need
/// no binding: they activate the focused row or marker (a GPUI keyboard
/// click), Enter to open and Space to select.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPreviousAgent, Some(KEY_CONTEXT)),
        KeyBinding::new("down", SelectNextAgent, Some(KEY_CONTEXT)),
        KeyBinding::new("backspace", CloseFocusedAgent, Some(KEY_CONTEXT)),
        KeyBinding::new("delete", CloseFocusedAgent, Some(KEY_CONTEXT)),
    ]);
}

/// Element id of an agent's expanded row.
pub fn agent_row_id(id: AgentId) -> ElementId {
    ElementId::Name(format!("agent-row-{id}").into())
}

/// Element id of an agent's compact marker.
pub fn agent_marker_id(id: AgentId) -> ElementId {
    ElementId::Name(format!("agent-marker-{id}").into())
}

/// Element id of `mark` on an agent's expanded row.
pub fn agent_mark_id(id: AgentId, mark: AgentMark) -> ElementId {
    ElementId::Name(format!("agent-mark-{id}-{}", mark.word()).into())
}

/// Element id of the repository picker's entry `ix` (in the picker's order).
pub fn repo_choice_id(ix: usize) -> ElementId {
    ("repo-choice", ix).into()
}

/// The agent a successful create returned, until the daemon's event adds it.
#[derive(Debug, Clone, Copy)]
struct AwaitedAgent {
    id: AgentId,
    /// The selection when the create started: if it changed by the time the
    /// agent appears, the user chose another agent and keeps it.
    selected_before: Option<AgentId>,
}

/// The pane's notifications replace each other rather than stack.
struct AgentsNotice;

pub struct AgentsPane {
    services: ShellServices,
    /// The pane's own focus, tracked on its root in both modes.
    focus: FocusHandle,
    /// One focus handle per agent, shared by its row and its marker.
    item_focus: HashMap<AgentId, FocusHandle>,
    /// The agents in the order last drawn, to find a gone one's neighbour.
    order: Vec<AgentId>,
    /// The New agent button's focus, where the focus goes when the last
    /// agent leaves.
    new_agent_focus: FocusHandle,
    /// The list's scroll position, so the keyboard keeps the selection in
    /// view.
    scroll: ScrollHandle,
    /// The create in flight, if any; the New agent button is disabled while
    /// it runs. Cancelling or giving up drops it.
    create_slot: CommandSlot,
    awaiting: Option<AwaitedAgent>,
    /// Closes in flight, so a second request for the same agent sends
    /// nothing.
    closing: CommandMap<AgentId>,
    _subscriptions: Vec<Subscription>,
}

impl AgentsPane {
    pub fn new(services: ShellServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe_in(&services.agents, window, |this, _, window, cx| {
                this.on_agents_changed(window, cx);
            }),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.chrome, |_, _, cx| cx.notify()),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Dropped) {
                        this.give_up_commands();
                        cx.notify();
                    }
                },
            ),
        ];
        Self {
            services,
            focus: cx.focus_handle(),
            item_focus: HashMap::new(),
            order: Vec::new(),
            new_agent_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            create_slot: CommandSlot::new(),
            awaiting: None,
            closing: CommandMap::new(),
            _subscriptions: subscriptions,
        }
    }

    fn on_agents_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_awaited(cx);
        self.keep_focus_in_the_list(window, cx);
        cx.notify();
    }

    /// The focused agent left the list: its focus handle is about to go,
    /// which would drop the focus out of the pane. Move it to the agent drawn
    /// below it (else above), or to the New agent button when none is left.
    fn keep_focus_in_the_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<AgentId> = self
            .services
            .agents
            .read(cx)
            .agents()
            .into_iter()
            .map(|agent| agent.id)
            .collect();
        let Some(gone) = self
            .item_focus
            .iter()
            .find(|(id, focus)| !ids.contains(id) && focus.is_focused(window))
            .map(|(id, _)| *id)
        else {
            return;
        };
        let stays = |id: &&AgentId| ids.contains(id);
        let neighbour = self.order.iter().position(|id| *id == gone).and_then(|at| {
            self.order[at + 1..]
                .iter()
                .find(stays)
                .or_else(|| self.order[..at].iter().rev().find(stays))
                .copied()
        });
        tracing::debug!(agent = %gone, ?neighbour, "the focused agent left the list");
        match neighbour.and_then(|id| self.item_focus.get(&id)) {
            Some(focus) => focus.focus(window, cx),
            None => self.new_agent_focus.focus(window, cx),
        }
    }

    /// Backspace or Delete: asks to close the agent whose row or marker has
    /// the focus (the same confirmation as the context menu's).
    fn close_focused(
        &mut self,
        _: &CloseFocusedAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self
            .item_focus
            .iter()
            .find(|(_, focus)| focus.is_focused(window))
            .map(|(id, _)| *id)
        else {
            return;
        };
        let Some((name, description)) = self
            .services
            .agents
            .read(cx)
            .agent(id)
            .map(|agent| (agent.name.clone(), close_description(agent)))
        else {
            return;
        };
        tracing::debug!(agent = %id, source = "keyboard", "close agent asked");
        close::confirm_close(cx.entity().downgrade(), id, name, description, window, cx);
    }

    /// The connection dropped while commands waited: their answers may never
    /// come (the daemon may still have done the work, which then arrives with
    /// the next snapshot), so stop waiting and notify.
    fn give_up_commands(&mut self) {
        self.create_slot.give_up();
        self.closing.give_up_all();
    }

    /// Whether a create is in flight.
    fn creating(&self) -> bool {
        self.create_slot.is_busy()
    }

    fn dispatch(&self, action: Action, cx: &mut Context<Self>) {
        ShellDispatcher::dispatch(&self.services, action, cx);
    }

    /// A click on an item, or Enter on the focused item, opens the agent's
    /// tab (or makes it the active one); Space on the focused item only
    /// selects.
    fn on_item_click(&mut self, id: AgentId, event: &ClickEvent, cx: &mut Context<Self>) {
        let opens = match event {
            ClickEvent::Keyboard(KeyboardClickEvent { button, .. }) => {
                *button == KeyboardButton::Enter
            }
            _ => true,
        };
        if opens {
            tracing::debug!(agent = %id, keyboard = event.is_keyboard(), "open agent tab");
            self.dispatch(Action::OpenTab(id), cx);
        } else {
            self.dispatch(Action::SelectAgent(id), cx);
        }
    }

    fn select_previous(
        &mut self,
        _: &SelectPreviousAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(false, window, cx);
    }

    fn select_next(&mut self, _: &SelectNextAgent, window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(true, window, cx);
    }

    /// Moves the selection one agent down (or up), stopping at the ends,
    /// focuses the newly selected item so Enter opens it, and scrolls it into
    /// view.
    fn move_selection(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (ids, selected) = {
            let agents_state = self.services.agents.read(cx);
            let ids: Vec<AgentId> = agents_state
                .agents()
                .into_iter()
                .map(|agent| agent.id)
                .collect();
            (ids, agents_state.selected())
        };
        let Some(last) = ids.len().checked_sub(1) else {
            return;
        };
        let current = selected.and_then(|selected| ids.iter().position(|id| *id == selected));
        let next = match (current, down) {
            (Some(ix), true) => (ix + 1).min(last),
            (Some(ix), false) => ix.saturating_sub(1),
            (None, true) => 0,
            (None, false) => last,
        };
        let id = ids[next];
        self.dispatch(Action::SelectAgent(id), cx);
        // The list's children are the rows (or markers), in this order.
        self.scroll.scroll_to_item(next);
        if let Some(focus) = self.item_focus.get(&id) {
            focus.focus(window, cx);
        }
    }

    /// Keeps one focus handle per open agent, and their order.
    fn sync_item_focus(&mut self, rows: &[AgentRowVm], cx: &mut Context<Self>) {
        self.order = rows.iter().map(|row| row.id).collect();
        self.item_focus
            .retain(|id, _| rows.iter().any(|row| row.id == *id));
        for row in rows {
            self.item_focus
                .entry(row.id)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
    }

    // ---- Drawing ----------------------------------------------------------

    /// The tooltip of agent `id`'s row and marker: its card, read each time
    /// it is drawn ([`card_of`]), so no card is built for an agent nobody
    /// points at. It keeps only the three handles the card reads.
    fn card_tooltip(&self, id: AgentId) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let sources = CardSources {
            meta: self.services.meta.clone(),
            agents: self.services.agents.clone(),
            intents: self.services.intents.clone(),
        };
        move |window, cx| {
            let sources = sources.clone();
            Tooltip::element(move |_, cx| {
                div().children(card_of(&sources, id, cx).map(|card| agent_card_view(card, cx)))
            })
            .build(window, cx)
        }
    }

    fn expanded_row(&self, row: AgentRowVm, paint: &Paint, cx: &Context<Self>) -> impl IntoElement {
        let id = row.id;
        let selected = row.selected;
        let (row_bg, name_color) = if selected {
            (paint.selected, paint.selected_foreground)
        } else {
            (paint.surface, paint.foreground)
        };
        let ring = paint.ring;
        let hover = paint.hover;
        h_flex()
            .id(agent_row_id(id))
            .role(Role::ListBoxOption)
            .test_support()
            .track_focus(&self.item_focus[&id])
            .aria_label(row.a11y_label.clone())
            .aria_selected(selected)
            .when(row.has_open_tab, |this| this.aria_description("Chat open"))
            .flex_none()
            .w_full()
            .min_h(rems(ROW_MIN_HEIGHT_REMS))
            .items_center()
            .gap_2()
            .pr_2()
            .bg(row_bg)
            .border_1()
            .border_color(row_bg)
            .when(!selected, |this| this.hover(move |style| style.bg(hover)))
            .focus_visible(move |style| style.border_color(ring))
            .on_click(cx.listener(move |this, event, _, cx| this.on_item_click(id, event, cx)))
            .tooltip(self.card_tooltip(id))
            .child(
                div()
                    .id(ACCENT_BAR_ID)
                    .test_support()
                    .flex_none()
                    .w(px(ACCENT_BAR_WIDTH))
                    // The row's height comes from its text, so stretch.
                    .self_stretch()
                    .when_some(paint.accent(row.accent_hue), |this, accent| this.bg(accent)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_1p5()
                            .items_center()
                            .child({
                                let (style, color) = paint.dot(&row, cx);
                                status_dot(style, ROW_DOT, color)
                                    .id(STATUS_DOT_ID)
                                    .test_support()
                            })
                            .child(
                                Label::new(row.name.clone())
                                    .text_sm()
                                    .text_color(name_color)
                                    .truncate(),
                            )
                            .children(row.marks.iter().map(|mark| {
                                div()
                                    .id(agent_mark_id(id, *mark))
                                    .test_support()
                                    .flex_none()
                                    .child(
                                        Label::new(mark.label())
                                            .text_xs()
                                            .text_color(paint.muted_foreground),
                                    )
                            })),
                    )
                    .child(
                        // A space as wide as the dot, then line 1's gap: the
                        // second line starts under the name at any text size.
                        h_flex()
                            .min_w_0()
                            .gap_1p5()
                            .child(div().flex_none().w(px(ROW_DOT)))
                            .child(
                                Label::new(
                                    row.intent_title
                                        .map_or(SharedString::from(row.state_label), Into::into),
                                )
                                .id(ROW_DETAIL_ID)
                                .text_xs()
                                .text_color(paint.muted_foreground)
                                .truncate(),
                            ),
                    ),
            )
            .context_menu(self.close_menu(id, row.name, cx))
    }

    fn compact_marker(
        &self,
        row: AgentRowVm,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let id = row.id;
        let (dot_style, dot_color) = paint.dot(&row, cx);
        let focus_ring = paint.foreground;
        div()
            .id(agent_marker_id(id))
            .role(Role::ListBoxOption)
            .test_support()
            .track_focus(&self.item_focus[&id])
            .aria_label(row.a11y_label.clone())
            .aria_selected(row.selected)
            .when(row.has_open_tab, |this| this.aria_description("Chat open"))
            .tooltip(self.card_tooltip(id))
            .relative()
            .flex_none()
            .size(px(MARKER_SIZE))
            .p(px(MARKER_INSET))
            .rounded(paint.radius + px(MARKER_INSET * 2.))
            .border_2()
            .border_color(if row.selected {
                paint.ring
            } else {
                paint.surface
            })
            .focus_visible(move |style| style.border_color(focus_ring))
            .on_click(cx.listener(move |this, event, _, cx| this.on_item_click(id, event, cx)))
            .child(
                div()
                    .id(SWATCH_ID)
                    .test_support()
                    .size_full()
                    .rounded(paint.radius)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(paint.accent(row.accent_hue), |this, accent| this.bg(accent))
                    .child(
                        Label::new(row.initial.clone())
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(paint.initial_color(row.accent_hue)),
                    ),
            )
            .child(
                // A ring in the pane's surface sets the dot off from the
                // agent color.
                div()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size(px(MARKER_DOT))
                    .p(px(MARKER_DOT_GAP))
                    .rounded_full()
                    .bg(paint.surface)
                    .child(
                        status_dot(dot_style, MARKER_DOT - 2. * MARKER_DOT_GAP, dot_color)
                            .id(STATUS_DOT_ID)
                            .test_support(),
                    ),
            )
            .context_menu(self.close_menu(id, row.name, cx))
    }
}

impl Focusable for AgentsPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AgentsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Read at each frame, not observed: the pane is a plain child of the
        // shell, drawn again when the intents store notifies.
        let offer = self.isolation_offered(cx);
        let (mode, rows, plan) = {
            let agents_state = self.services.agents.read(cx);
            let intents = self.services.intents.read(cx);
            let repos = agents_state.repos();
            let plan = new_agent_plan_offering(repos, agents_state.last_repo_id(), offer);
            let choices = match &plan {
                NewAgentPlan::Pick {
                    repos: picked,
                    preselected,
                } => new_agent_entries(repos, picked, *preselected, offer),
                _ => Vec::new(),
            };
            (
                self.services.chrome.read(cx).left_pane_mode(),
                agent_rows_from(
                    agents_state.agents(),
                    agents_state.selected(),
                    agents_state.tabs(),
                    |id| intents.intent(id).map(|i| i.content.title.clone()),
                ),
                (plan, choices),
            )
        };
        self.sync_item_focus(&rows, cx);
        let paint = Paint::new(self.services.appearance.read(cx).shared_native_theme(), cx);
        let compact = mode == LeftPaneMode::Compact;
        let new_agent = self.new_agent_button(compact, plan, &paint, cx);
        let list = v_flex()
            .id(AGENT_LIST_ID)
            .role(Role::ListBox)
            .test_support()
            .aria_label("Agents")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);

        // The focus is tracked on the root in both modes, so switching modes
        // never drops a focused pane out of the tree.
        v_flex()
            .id(LEFT_PANE_CONTENT_ID)
            // Observed before `track_focus`, so tests can read its focus.
            .test_support()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::close_focused))
            .size_full()
            .bg(paint.surface)
            .text_color(paint.foreground)
            .map(|this| match mode {
                LeftPaneMode::Expanded => this
                    .child(
                        h_flex()
                            .flex_none()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .pl_3()
                            .pr_1()
                            .py_2()
                            .child(
                                div()
                                    .id(EXPANDED_TITLE_ID)
                                    // A node needs an id and a role to reach
                                    // assistive technology.
                                    .role(Role::Heading)
                                    .test_support()
                                    .aria_label("Agents")
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Agents"),
                            )
                            .child(new_agent),
                    )
                    .child(if rows.is_empty() {
                        // A `Label` is in the accessibility tree; plain text
                        // is not.
                        Label::new(NO_AGENTS_TEXT)
                            .id(AGENTS_EMPTY_ID)
                            .px_3()
                            .text_xs()
                            .text_color(paint.muted_foreground)
                            .into_any_element()
                    } else {
                        list.gap_0p5()
                            .children(
                                rows.into_iter()
                                    .map(|row| self.expanded_row(row, &paint, cx)),
                            )
                            .into_any_element()
                    }),
                LeftPaneMode::Compact => this.items_center().gap_2().pt_2().child(new_agent).child(
                    list.items_center().gap_1p5().pb_2().children(
                        rows.into_iter()
                            .map(|row| self.compact_marker(row, &paint, cx)),
                    ),
                ),
            })
    }
}

/// A status dot of `size` px in `style` ([`state_dot`]): a filled disc, or a
/// hollow 2 px ring; dimmed at half opacity. The Intents pane's cards draw
/// their dots with it too.
pub(crate) fn status_dot(style: DotStyle, size: f32, color: Hsla) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded_full()
        .map(|this| {
            if style.filled {
                this.bg(color)
            } else {
                this.border_2().border_color(color)
            }
        })
        .when(style.dimmed, |this| this.opacity(DIMMED))
}

/// What an agent's card reads: the runtime shown, the agents, and the
/// intents with the runtime's agent defaults.
#[derive(Clone)]
struct CardSources {
    meta: Entity<WorkspaceMeta>,
    agents: Entity<WorkspaceAgentsState>,
    intents: Entity<IntentsState>,
}

/// The card of agent `id` as `sources` have it now: its intent, the
/// runtime's agent defaults, and the runtime as the runtime selector names
/// it. `None` once the agent is gone.
fn card_of(sources: &CardSources, id: AgentId, cx: &App) -> Option<AgentCardVm> {
    let runtime = sources
        .meta
        .read(cx)
        .shown_runtime()
        .map_or_else(|| THIS_COMPUTER.to_owned(), runtime_shown_name);
    let intents = sources.intents.read(cx);
    let agent = sources.agents.read(cx).agent(id)?;
    let intent = agent.intent_id.and_then(|intent| intents.intent(intent));
    Some(agent_card(
        agent,
        intent,
        &runtime,
        intents.agent_defaults(),
    ))
}

/// The card ([`AgentCardVm`]) inside the kit's tooltip, at a fixed width:
/// the agent's line, the heading (semibold, at most two lines) and the body
/// (at most four lines; none when it is empty), each cut with "…"; a
/// divider; then the details, a label column and a value column whose
/// values are cut to one line. The body is plain text, so nothing in it can
/// be clicked.
fn agent_card_view(card: AgentCardVm, cx: &App) -> impl IntoElement {
    let (foreground, muted) = (cx.theme().popover_foreground, cx.theme().muted_foreground);
    v_flex()
        .id(AGENT_CARD_ID)
        .test_support()
        .w(rems(CARD_WIDTH_REMS))
        .gap_1()
        .py_1()
        .when_some(card.agent_line, |this, line| {
            this.child(Label::new(line).text_xs().text_color(muted).truncate())
        })
        .child(
            Label::new(card.heading)
                .text_sm()
                .text_color(foreground)
                .font_weight(FontWeight::SEMIBOLD)
                .line_clamp(CARD_HEADING_LINES)
                .text_ellipsis(),
        )
        .when(!card.body.is_empty(), |this| {
            this.child(
                Label::new(card.body)
                    .text_xs()
                    .text_color(muted)
                    .line_clamp(CARD_BODY_LINES)
                    .text_ellipsis(),
            )
        })
        .child(div().my_1().h(px(1.)).w_full().bg(cx.theme().border))
        .children(card.details.into_iter().map(|(label, value)| {
            h_flex()
                .id(label)
                .w_full()
                .gap_2()
                .child(
                    Label::new(label)
                        .flex_none()
                        .w(rems(CARD_LABEL_REMS))
                        .text_xs()
                        .text_color(muted),
                )
                .child(
                    Label::new(value)
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(foreground)
                        .truncate(),
                )
        }))
}

/// The colors one frame of the pane paints with, all from the theme.
struct Paint {
    /// Shared with the state: no copy of the theme per frame.
    native: Option<Rc<NativeTheme>>,
    surface: Hsla,
    foreground: Hsla,
    muted_foreground: Hsla,
    /// A selected row's background and text.
    selected: Hsla,
    selected_foreground: Hsla,
    hover: Hsla,
    /// The selection ring of a marker and the focus ring of a row.
    ring: Hsla,
    radius: Pixels,
}

impl Paint {
    fn new(native: Option<Rc<NativeTheme>>, cx: &App) -> Self {
        let (surface, foreground) = region_paint(native.as_deref(), Region::LeftPane, cx);
        let token = |name: &str| region_token_paint(native.as_deref(), Region::LeftPane, name, cx);
        Self {
            surface,
            foreground,
            muted_foreground: token("muted-foreground"),
            selected: token("accent"),
            selected_foreground: token("accent-foreground"),
            hover: token("muted"),
            ring: token("ring"),
            radius: cx.theme().radius,
            native,
        }
    }

    /// The agent color for `hue`; `None` only without a native theme.
    fn accent(&self, hue: f32) -> Option<Hsla> {
        self.native
            .as_ref()
            .map(|native| srgb_to_hsla(agent_accent(native, hue)))
    }

    /// The text color of an initial drawn on the agent color for `hue`: the
    /// more readable of two theme tokens ([`initial_text_color`]).
    fn initial_color(&self, hue: f32) -> Hsla {
        self.native
            .as_ref()
            .and_then(|native| initial_text_color(native, agent_accent(native, hue)))
            .map_or(self.foreground, srgb_to_hsla)
    }

    /// A row's status dot: its shape ([`state_dot`]) and its token's color,
    /// read in the pane ([`region_token_paint`]: an idle dot's
    /// `muted-foreground` is the pane's muted text).
    fn dot(&self, row: &AgentRowVm, cx: &App) -> (DotStyle, Hsla) {
        let style = state_dot(row.state_kind);
        let color = region_token_paint(self.native.as_deref(), Region::LeftPane, style.token, cx);
        (style, color)
    }
}

/// A failed command: a notification, and the status bar's error message
/// "<title>: <text>".
fn notify_failure(
    chrome: &Entity<ChromeState>,
    title: &'static str,
    text: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let text: SharedString = text.into();
    chrome.update(cx, |chrome, cx| {
        chrome.set_status(StatusMessage::error(format!("{title}: {text}")), false, cx);
    });
    notify(NotificationType::Error, Some(title), text, window, cx);
}

/// A failure caused by the connection (not connected, the link stopped, the
/// daemon silent): a notification only. The status bar already says what the
/// connection is doing, and an error left there would outlive it.
pub(crate) fn notify_unreachable(
    title: &'static str,
    text: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    notify(NotificationType::Error, Some(title), text, window, cx);
}

/// A command's [`LinkError`]: an unreachable daemon is a notification only,
/// anything the daemon answered is a failure with a status.
pub(crate) fn notify_link_error(
    chrome: &Entity<ChromeState>,
    title: &'static str,
    error: &LinkError,
    window: &mut Window,
    cx: &mut App,
) {
    let text = command_error_text(error);
    match error {
        LinkError::NotConnected | LinkError::Stopped => notify_unreachable(title, text, window, cx),
        LinkError::Client(_) => notify_failure(chrome, title, text, window, cx),
    }
}

/// As [`notify_link_error`], with the daemon's sentence on one line of at most
/// `MAX_SHOWN_MESSAGE_CHARS` ([`shown_text`]): for a sentence that may hold a plugin's or a
/// sign-in row's words.
pub(crate) fn notify_link_error_in_one_line(
    chrome: &Entity<ChromeState>,
    title: &'static str,
    error: &LinkError,
    window: &mut Window,
    cx: &mut App,
) {
    let text = shown_text(&command_error_text(error), MAX_SHOWN_MESSAGE_CHARS);
    match error {
        LinkError::NotConnected | LinkError::Stopped => notify_unreachable(title, text, window, cx),
        LinkError::Client(_) => notify_failure(chrome, title, text, window, cx),
    }
}

/// Shows a transient notification whose text is a [`Label`] with id
/// [`NOTICE_ID`] (so it is readable by assistive technology and by tests). A
/// newer one replaces an older one.
fn notify(
    kind: NotificationType,
    title: Option<&'static str>,
    text: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let text: SharedString = text.into();
    // The title and the kind only: the text can quote a repository, a branch or a plugin's words.
    tracing::debug!(kind = ?kind, title = title.unwrap_or(""), "agents notice");
    window.push_notification(
        Notification::new()
            .id::<AgentsNotice>()
            .with_type(kind)
            .when_some(title, |note, title| note.title(title))
            .content(move |_, _, cx| {
                Label::new(text.clone())
                    .id(NOTICE_ID)
                    .text_sm()
                    .text_color(cx.theme().popover_foreground)
                    .into_any_element()
            }),
        cx,
    );
}
