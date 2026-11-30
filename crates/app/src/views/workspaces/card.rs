//! The Workspace card, at the top of the left pane ([`WorkspaceCard`]): the
//! open Workspace, its runtime and how its connection is, a popover with
//! what its runtime reads, and a menu to open another Workspace or the start
//! page.
//!
//! Expanded, the card is a button with the dot, the name and, under it, the
//! runtime's line ([`CARD_RUNTIME_ID`]): an element of its own, reading
//! <line> ([`CardVm::line`], without the word the popover and the names put
//! before it) and named "Runtime: <line>" ([`CardVm::runtime_a11y_label`]),
//! that names the Workspace's runtime and, for one on another machine while
//! connected, how it is reached (HTTPS or an SSH port-forward). Too long for
//! the card, it is cut with an ellipsis. The name carries the card's tooltip
//! ([`CARD_NAME_ID`], [`CardVm::tooltip`]). Compact, the card is a
//! marker with the name's initial and the dot ([`CARD_MARKER_ID`]), which
//! is its one keyboard stop and its button for assistive technology. In both
//! the accessible label says the name, the line and the connection
//! ([`CardVm::a11y_label`]). The dot and the line follow the connection and
//! the path the link took
//! ([`ShellModel::data_path`](crate::model::ShellModel::data_path)): the
//! card observes the shell's state.
//!
//! **The runtime's popover** ([`RUNTIME_INFO_ID`]) says what the runtime
//! reads, under the card: the line; on an SSH port-forward, why (and, on the
//! port-forward the Workspace always uses, that its daemon still listens for
//! HTTPS when it was started so); then,
//! connected, a held queue's sentence in `status-warn` and the machine's
//! readings ([`ShellState::runtime_info`]), or [`NO_READINGS_TEXT`] before
//! the daemon's status is known; not connected, the connection's word. The
//! compact card's popover names the Workspace first. It is built from the
//! shell's state at each frame, so what it shows follows the state while it
//! is open. It shows while the pointer rests on the runtime's line (the
//! compact card itself), after [`OPEN_DELAY`], and until [`CLOSE_DELAY`]
//! after the pointer has left the line and the popover; and while the line
//! (the compact card) has the keyboard's focus. It takes no focus and holds
//! nothing that does. Escape closes it while it shows, wherever the focus
//! is, and does nothing else. It never shows over the card's menu, the
//! start page or the feedback annotator. Its text is also the line's (the compact card's) accessible
//! description, so a screen reader hears it with the line.
//!
//! The runtime's line is a keyboard stop of its own inside the card's
//! button: Tab reaches the card, then its line; a `Group` named and
//! described, so a screen reader hears it when the focus comes to it. A
//! press on it opens the card's menu, as a press anywhere on the card does,
//! and takes no focus; Enter and Space on it open the menu too (the menu's
//! own keys), and the focus comes back to it when the menu closes.
//!
//! While the runtime's queue is held the card carries a dot in
//! `status-warn` ([`CARD_RUNTIME_MARK_ID`]): at the end of the line, or at
//! the compact card's top right; its names end with ", queue held".
//!
//! A click opens the menu: every Workspace this version opens, by name, the
//! open one checked ([`card_choices`]), then [`NEW_WORKSPACE_ITEM`] and
//! [`WORKSPACES_ITEM`]. The menu is built as it opens, from the root's list
//! as it is then, so a Workspace renamed or removed on the start page shows
//! so. A choice runs on the root after the menu's click (`window.defer`),
//! outside any update of the shell: opening a Workspace drops the shell that
//! draws this card.
//!
//! The shell owns its card and the root keeps no handle on it, so the card
//! goes with its shell; it holds the shell's state weakly besides, so it
//! never keeps the state of a shell a switch dropped.
//!
//! Every color comes from the theme: the left pane's surface and foreground
//! ([`region_paint`]) and tokens ([`token_paint`]); the dot is the agents
//! pane's [`status_dot`]; the popover has the kit's popover surface.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::{Popup, RoleOverride};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, ThemeStyled as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, px, Anchor, AnyElement, AnyView, AnyWindowHandle, App, ClickEvent, Context,
    ElementId, Empty, Entity, FocusHandle, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, TestSupportExt as _, WeakEntity, Window,
};

use crate::app_root::AppRoot;
use crate::limits_vm::{RuntimeInfoVm, NO_READINGS_TEXT};
use crate::shell_state::ShellState;
use crate::theme_adapter::{region_paint, token_paint, Region};
use crate::view_models::LeftPaneMode;
use crate::views::agents::status_dot;
use crate::workspace_vm::{
    card_choices, card_dot, card_status_of, card_status_text, card_vm_with, CardChoiceVm,
    CardStatus, CardVm, NEW_WORKSPACE_ITEM, WORKSPACES_ITEM,
};
use crate::workspaces::{Workspace, WorkspaceId};

/// Element id of the card: the button that opens its menu, in both modes.
pub const CARD_ID: &str = "workspace-card";
/// Element id of the card's dot.
pub const CARD_DOT_ID: &str = "workspace-dot";
/// Element id of the expanded card's name, which carries the card's
/// tooltip.
pub const CARD_NAME_ID: &str = "workspace-card-name";
/// Element id of the expanded card's runtime line, under the Workspace's
/// name: it reads <line>, and its accessible name is "Runtime: <line>".
pub const CARD_RUNTIME_ID: &str = "workspace-card-runtime";
/// Element id of the compact card's square, its keyboard stop.
pub const CARD_MARKER_ID: &str = "workspace-marker";
/// Element id of the mark of a held queue: at the end of the runtime's
/// line, or on the compact card.
pub const CARD_RUNTIME_MARK_ID: &str = "workspace-card-runtime-mark";
/// Element id of the runtime's popover.
pub const RUNTIME_INFO_ID: &str = "runtime-info";
/// Element id of the menu's [`NEW_WORKSPACE_ITEM`].
pub const NEW_WORKSPACE_ITEM_ID: &str = "workspace-menu-new";
/// Element id of the menu's [`WORKSPACES_ITEM`].
pub const WORKSPACES_ITEM_ID: &str = "workspace-menu-page";
/// Element id of the frame the runtime's popover hangs from: the whole card.
const INFO_HOST_ID: &str = "workspace-card-info";

/// How long the pointer rests on the runtime's line before its popover
/// shows, and how long after the pointer has left the line and the popover
/// it goes: the kit's hover card's delays.
const OPEN_DELAY: Duration = Duration::from_millis(600);
const CLOSE_DELAY: Duration = Duration::from_millis(300);

/// The expanded card's dot, as an agent row's.
const CARD_DOT: f32 = 8.;
/// The compact card's box and its color square, as an agent marker's.
const MARKER_SIZE: f32 = 40.;
const MARKER_INSET: f32 = 4.;
/// The compact card's dot, with its ring in the pane's surface.
const MARKER_DOT: f32 = 12.;
const MARKER_DOT_GAP: f32 = 2.;
/// A held queue's mark, as a rail tool's: its size and, on the compact
/// card, its inset from the top right corner.
const MARK_SIZE: f32 = 6.;
const MARK_INSET: f32 = 3.;
/// The runtime's popover: its gap under the card, its widest, and the room
/// it leaves to the window's bottom edge (the kit's popups keep this much
/// from every edge).
const INFO_GAP: f32 = 4.;
const INFO_MAX_WIDTH: f32 = 400.;
const INFO_WINDOW_MARGIN: f32 = 8.;
/// The least height the popover is given, however little room is left.
const INFO_MIN_HEIGHT: f32 = 48.;

/// Element id of Workspace `id`'s item in the card's menu.
pub fn workspace_choice_id(id: &WorkspaceId) -> ElementId {
    ElementId::Name(format!("workspace-choice-{id}").into())
}

/// What a choice in the card's menu asks of the root.
#[derive(Debug, Clone)]
enum Choice {
    Open(WorkspaceId),
    NewWorkspace,
    Page,
}

/// The card of one shell's Workspace.
pub struct WorkspaceCard {
    root: WeakEntity<AppRoot>,
    /// The shell's state, held weakly: see the module's doc.
    state: WeakEntity<ShellState>,
    workspace: Workspace,
    /// The keyboard's stop that shows the runtime's popover: the runtime's
    /// line in the expanded card, the card itself in the compact one.
    info_focus: FocusHandle,
    info: InfoState,
    /// Where the last frame drew the card's bottom edge: the popover under
    /// it is given the room down to the window's edge, and scrolls beyond.
    card_bottom: Rc<Cell<Pixels>>,
    _observe: Subscription,
    _escape: Subscription,
}

/// Whether the runtime's popover shows: where the pointer is, and what
/// else decides it.
#[derive(Default)]
struct InfoState {
    /// The pointer is on the runtime's line (the compact card).
    on_trigger: bool,
    /// The pointer is on the popover.
    on_popover: bool,
    /// The pointer opened it: [`OPEN_DELAY`] after it came to the line,
    /// until [`CLOSE_DELAY`] after it left the line and the popover.
    hovered: bool,
    /// Escape closed it: closed until the pointer comes back to the line,
    /// or the focus leaves the line and comes back.
    dismissed: bool,
    /// The card's menu is open: nothing shows over it.
    menu_open: bool,
    /// The line had the focus at the last frame.
    focused: bool,
    /// The window the last frame drew the popover in, if it did.
    shown_in: Option<AnyWindowHandle>,
    /// The open or close the pointer asked for, waiting for its delay.
    timer: Option<Task<()>>,
}

impl WorkspaceCard {
    /// The card of `workspace`, whose shell's state is `state`; its menu's
    /// choices go to `root`.
    pub fn new(
        root: WeakEntity<AppRoot>,
        state: Entity<ShellState>,
        workspace: Workspace,
        cx: &mut Context<Self>,
    ) -> Self {
        let card = cx.weak_entity();
        // Escape closes the popover first, wherever the focus is, and goes
        // no further: what it would close is under the popover.
        let escape = cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            if key.key != "escape" || key.modifiers.modified() {
                return;
            }
            let shown_here = Some(window.window_handle());
            let _ = card.update(cx, |card, cx| {
                if card.info.shown_in == shown_here {
                    card.dismiss_info(cx);
                    cx.stop_propagation();
                }
            });
        });
        Self {
            _observe: cx.observe(&state, |_, _, cx| cx.notify()),
            _escape: escape,
            info_focus: cx.focus_handle().tab_stop(true),
            info: InfoState::default(),
            card_bottom: Rc::default(),
            state: state.downgrade(),
            root,
            workspace,
        }
    }

    /// The pointer came to, or left, the runtime's line (the compact card).
    fn trigger_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.info.on_trigger = hovered;
        if hovered {
            self.info.dismissed = false;
            if self.info.hovered {
                self.info.timer = None;
            } else {
                self.hover_after(OPEN_DELAY, true, cx);
            }
        } else if !self.info.on_popover {
            self.hover_after(CLOSE_DELAY, false, cx);
        }
    }

    /// The pointer came to, or left, the popover.
    fn popover_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.info.on_popover = hovered;
        if hovered {
            self.info.timer = None;
        } else if !self.info.on_trigger {
            self.hover_after(CLOSE_DELAY, false, cx);
        }
    }

    /// Opens (`open`) or closes the popover for the pointer after `delay`,
    /// unless the pointer asks for something else first: the pointer coming
    /// back to the line, or into the popover, drops a close that waits.
    fn hover_after(&mut self, delay: Duration, open: bool, cx: &mut Context<Self>) {
        self.info.timer = Some(cx.spawn(async move |card, cx| {
            cx.background_executor().timer(delay).await;
            let _ = card.update(cx, |card, cx| {
                card.info.hovered = open;
                cx.notify();
            });
        }));
    }

    /// Escape: the popover closes and stays closed for now. It is not
    /// shown from here on, until a frame draws it again.
    fn dismiss_info(&mut self, cx: &mut Context<Self>) {
        self.info.dismissed = true;
        self.info.hovered = false;
        self.info.timer = None;
        self.info.shown_in = None;
        cx.notify();
    }

    /// The card's menu opened or closed.
    fn menu_changed(&mut self, open: bool, cx: &mut Context<Self>) {
        self.info.menu_open = open;
        if open {
            self.info.hovered = false;
            self.info.timer = None;
        }
        cx.notify();
    }

    /// What the card's menu tells the card when it opens or closes.
    fn menu_listener(&self, cx: &Context<Self>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let card = cx.weak_entity();
        move |open, _, cx| {
            let open = *open;
            let _ = card.update(cx, |card, cx| card.menu_changed(open, cx));
        }
    }
}

/// The colors one frame of the card paints with, all from the theme.
struct Paint {
    surface: Hsla,
    foreground: Hsla,
    muted_foreground: Hsla,
    border: Hsla,
    /// The compact card's square and its initial.
    marker: Hsla,
    marker_foreground: Hsla,
    dot: Hsla,
    /// A held queue: its mark and its sentence.
    warn: Hsla,
    popover_foreground: Hsla,
}

impl Render for WorkspaceCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.state.upgrade() else {
            // Nothing is drawn: Escape is no longer the popover's.
            self.info.shown_in = None;
            return Empty.into_any_element();
        };
        let (vm, info, mode, native) = {
            let state = state.read(cx);
            let status = card_status_of(state.banner().as_ref());
            let info = state.runtime_info();
            let held = info.as_ref().is_some_and(|info| info.held.is_some());
            (
                card_vm_with(
                    &self.workspace,
                    state.runtime_name(),
                    status,
                    state.model().data_path(),
                    held,
                ),
                info,
                state.left_pane_mode(),
                state.shared_native_theme(),
            )
        };
        let native = native.as_deref();
        let (surface, foreground) = region_paint(native, Region::LeftPane, cx);
        let token = |name: &str| token_paint(native, name, cx);
        let paint = Paint {
            surface,
            foreground,
            muted_foreground: token("muted-foreground"),
            border: token("border"),
            marker: token("secondary"),
            marker_foreground: token("secondary-foreground"),
            dot: token(card_dot(vm.status).token),
            warn: token("status-warn"),
            popover_foreground: token("popover-foreground"),
        };

        // Whether the popover shows, from this frame's focus and state.
        let focused = self.info_focus.is_focused(window);
        if focused && !self.info.focused {
            self.info.dismissed = false;
        }
        self.info.focused = focused;
        // Nothing shows over the start page, nor over the feedback
        // annotator, which covers the window.
        let (page_shown, annotating) = self.root.upgrade().map_or((false, false), |root| {
            let root = root.read(cx);
            let annotating = root.shell().read(cx).annotator().is_some();
            (root.page_shown(), annotating)
        });
        let open = (self.info.hovered || focused)
            && !self.info.dismissed
            && !self.info.menu_open
            && !page_shown
            && !annotating;
        self.info.shown_in = open.then(|| window.window_handle());

        let is_compact = mode == LeftPaneMode::Compact;
        let description = info_description(&vm, info.as_ref());
        let popover = open.then(|| {
            let mut lines = Vec::new();
            if is_compact {
                lines.push(InfoLine::title(vm.name.clone()));
            }
            lines.push(InfoLine::plain(vm.shown_line()));
            lines.extend(info_lines(&vm, info.as_ref()));
            let room = window.viewport_size().height
                - self.card_bottom.get()
                - px(INFO_GAP + INFO_WINDOW_MARGIN);
            info_popover(
                lines,
                description.clone(),
                room.max(px(INFO_MIN_HEIGHT)),
                &paint,
                cx,
            )
        });

        let root = self.root.clone();
        let menu = move |menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>| {
            // Read as the menu opens: the list as it is now.
            let choices = root.upgrade().map_or_else(Vec::new, |root| {
                let root = root.read(cx);
                card_choices(root.list(), root.open_id())
            });
            card_menu(menu, choices, &root)
        };
        let menu_listener = self.menu_listener(cx);
        // A line under the card sets it off from the agents.
        let frame = div()
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(paint.border);
        let card = match mode {
            LeftPaneMode::Expanded => {
                let line = runtime_line(&vm, description, &self.info_focus, &paint, window, cx);
                expanded(vm, line, &paint)
                    .dropdown_menu_with_anchor(Anchor::TopLeft, menu)
                    .on_open_change(menu_listener)
                    .into_any_element()
            }
            LeftPaneMode::Compact => compact(
                vm,
                description,
                &self.info_focus,
                &paint,
                menu,
                menu_listener,
                window,
                cx,
            ),
        };
        // Note where the card ends, for the next frame's popover.
        let card_bottom = self.card_bottom.clone();
        let card = div().relative().child(card).child(
            canvas(
                move |bounds, _, _| card_bottom.set(bounds.bottom()),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
            .top_0()
            .left_0(),
        );
        // The popover hangs from the whole card, so it never covers the
        // name or the card's menu button.
        let host = Popup::new(INFO_HOST_ID, card)
            .anchor(Anchor::TopLeft)
            .offset(px(INFO_GAP))
            .when(!is_compact, |host| host.w_full())
            .when_some(popover, |host, popover| host.content(popover));
        match mode {
            LeftPaneMode::Expanded => frame.p_1().child(host).into_any_element(),
            LeftPaneMode::Compact => frame
                .flex()
                .justify_center()
                .py_2()
                .child(host)
                .into_any_element(),
        }
    }
}

/// The expanded card's button: the dot, then the name over the runtime's
/// `line`.
fn expanded(vm: CardVm, line: impl IntoElement, paint: &Paint) -> Button {
    Button::new(CARD_ID)
        .ghost()
        .w_full()
        .h_auto()
        .px_2()
        .py_1p5()
        .dropdown_caret(true)
        .accessibility_label(vm.a11y_label)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(
                    status_dot(card_dot(vm.status), CARD_DOT, paint.dot)
                        .id(CARD_DOT_ID)
                        .test_support(),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .id(CARD_NAME_ID)
                                .test_support()
                                .tooltip(tooltip_of(vm.tooltip))
                                .child(
                                    Label::new(vm.name)
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(paint.foreground)
                                        .truncate(),
                                ),
                        )
                        .child(line),
                ),
        )
}

/// The runtime's line of the expanded card: an element of its own, apart
/// from the name, and a keyboard stop; the held queue's mark at its end.
/// It shows the popover while the pointer rests on it or it has the focus.
fn runtime_line(
    vm: &CardVm,
    description: String,
    focus: &FocusHandle,
    paint: &Paint,
    window: &Window,
    cx: &mut Context<WorkspaceCard>,
) -> impl IntoElement {
    let focused = focus.is_focused(window);
    h_flex()
        .id(CARD_RUNTIME_ID)
        .role(Role::Group)
        .test_support()
        .track_focus(focus)
        .aria_label(vm.runtime_a11y_label.clone())
        .aria_description(description)
        .on_hover(cx.listener(|card, hovered: &bool, _, cx| card.trigger_hovered(*hovered, cx)))
        // A press opens the card's menu, as anywhere on the card, and does
        // not take the focus.
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .relative()
        .min_w_0()
        .gap_1()
        .items_center()
        .child(
            // The line alone: the card is narrow, and its names, tooltip
            // and popover say whose line it is.
            Label::new(vm.line.clone())
                .text_xs()
                .text_color(paint.muted_foreground)
                .min_w_0()
                .truncate(),
        )
        .when(vm.held, |line| line.child(mark(paint.warn)))
        .when(focused, |line| line.focus_ring_style(window, cx))
}

/// A held queue's mark: a dot in `color`.
fn mark(color: Hsla) -> impl IntoElement + gpui_kit::Styled {
    div()
        .id(CARD_RUNTIME_MARK_ID)
        .test_support()
        .flex_none()
        .size(px(MARK_SIZE))
        .rounded_full()
        .bg(color)
}

/// What the card's tooltip shows: `text`, its lines as they are.
fn tooltip_of(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = SharedString::from(text);
    move |window, cx| {
        let text = text.clone();
        Tooltip::element(move |_, _| Label::new(text.clone())).build(window, cx)
    }
}

/// The compact card: the initial on a square, the dot at its corner and a
/// held queue's mark at its top right.
///
/// The square ([`CARD_MARKER_ID`]) is the card's keyboard stop and its node
/// for assistive technology: a button named as the card and described by
/// `description`, the runtime's popover's text. The kit's button around it
/// opens the menu and is left out of the tree, and out of the Tab order: it
/// takes a description only with a tooltip of its own, which would show
/// beside the popover.
#[allow(clippy::too_many_arguments)]
fn compact(
    vm: CardVm,
    description: String,
    focus: &FocusHandle,
    paint: &Paint,
    menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    menu_listener: impl Fn(&bool, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &mut Context<WorkspaceCard>,
) -> AnyElement {
    let focused = focus.is_focused(window);
    let marker = div()
        .id(CARD_MARKER_ID)
        .role(Role::Button)
        .test_support()
        .track_focus(focus)
        .aria_label(vm.a11y_label.clone())
        .aria_description(description)
        .on_hover(cx.listener(|card, hovered: &bool, _, cx| card.trigger_hovered(*hovered, cx)))
        // A press opens the card's menu and does not take the focus.
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .relative()
        .size_full()
        .child(
            div()
                .size_full()
                .rounded_md()
                .flex()
                .items_center()
                .justify_center()
                .bg(paint.marker)
                .child(
                    Label::new(vm.initial)
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(paint.marker_foreground),
                ),
        )
        .when(vm.held, |marker| {
            marker.child(
                mark(paint.warn)
                    .absolute()
                    .top(px(MARK_INSET))
                    .right(px(MARK_INSET)),
            )
        })
        .child(
            // A ring in the pane's surface sets the dot off from the square.
            div()
                .absolute()
                .right(px(-MARKER_DOT_GAP))
                .bottom(px(-MARKER_DOT_GAP))
                .size(px(MARKER_DOT))
                .p(px(MARKER_DOT_GAP))
                .rounded_full()
                .bg(paint.surface)
                .child(
                    status_dot(
                        card_dot(vm.status),
                        MARKER_DOT - 2. * MARKER_DOT_GAP,
                        paint.dot,
                    )
                    .id(CARD_DOT_ID)
                    .test_support(),
                ),
        )
        .when(focused, |marker| marker.focus_ring_style(window, cx));
    Button::new(CARD_ID)
        .ghost()
        .size(px(MARKER_SIZE))
        .p(px(MARKER_INSET))
        .role(RoleOverride::Presentational)
        .tab_stop(false)
        .accessibility_label(vm.a11y_label)
        .child(marker)
        .dropdown_menu_with_anchor(Anchor::TopLeft, menu)
        .on_open_change(menu_listener)
        .into_any_element()
}

/// One line of the runtime's popover.
struct InfoLine {
    text: String,
    /// A held queue's sentence, in `status-warn`.
    warn: bool,
    /// The Workspace's name, in the compact card's popover.
    title: bool,
}

impl InfoLine {
    fn plain(text: String) -> Self {
        Self {
            text,
            warn: false,
            title: false,
        }
    }

    fn title(text: String) -> Self {
        Self {
            title: true,
            ..Self::plain(text)
        }
    }

    fn warn(text: String) -> Self {
        Self {
            warn: true,
            ..Self::plain(text)
        }
    }
}

/// What the popover says under the runtime's line: on an SSH port-forward,
/// why, and under it that a daemon still listens for HTTPS when it does;
/// then, connected, the hold and the readings, or [`NO_READINGS_TEXT`]
/// when there are none yet; not connected, the connection's word.
fn info_lines(vm: &CardVm, info: Option<&RuntimeInfoVm>) -> Vec<InfoLine> {
    let mut lines: Vec<InfoLine> = vm
        .reason
        .iter()
        .chain(&vm.still_listens)
        .cloned()
        .map(InfoLine::plain)
        .collect();
    if vm.status != CardStatus::Connected {
        lines.push(InfoLine::plain(card_status_text(vm.status).to_owned()));
        return lines;
    }
    match info.filter(|info| info.held.is_some() || !info.readings.is_empty()) {
        Some(info) => {
            lines.extend(info.held.iter().cloned().map(InfoLine::warn));
            lines.extend(info.readings.iter().cloned().map(InfoLine::plain));
        }
        None => lines.push(InfoLine::plain(NO_READINGS_TEXT.to_owned())),
    }
    lines
}

/// [`info_lines`] on one line for a screen reader: the line's (the compact
/// card's) accessible description, and the popover's name.
fn info_description(vm: &CardVm, info: Option<&RuntimeInfoVm>) -> String {
    let mut parts: Vec<String> = vm.reason.iter().chain(&vm.still_listens).cloned().collect();
    parts.push(if vm.status != CardStatus::Connected {
        card_status_text(vm.status).to_owned()
    } else {
        info.map(RuntimeInfoVm::text)
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| NO_READINGS_TEXT.to_owned())
    });
    parts.join(" ")
}

/// The runtime's popover: `lines`, top to bottom, on the kit's popover
/// surface, at most `max_height` high (it scrolls beyond); a tooltip named
/// `description` for assistive technology.
fn info_popover(
    lines: Vec<InfoLine>,
    description: String,
    max_height: Pixels,
    paint: &Paint,
    cx: &mut Context<WorkspaceCard>,
) -> impl IntoElement {
    let (warn, foreground) = (paint.warn, paint.popover_foreground);
    v_flex()
        .id(RUNTIME_INFO_ID)
        .role(Role::Tooltip)
        .test_support()
        .aria_label(description)
        .on_hover(cx.listener(|card, hovered: &bool, _, cx| card.popover_hovered(*hovered, cx)))
        .popover_style(cx)
        .max_w(px(INFO_MAX_WIDTH))
        .max_h(max_height)
        .overflow_y_scroll()
        .px_3()
        .py_2()
        .gap_1()
        .children(lines.into_iter().map(move |line| {
            Label::new(line.text)
                .text_xs()
                .text_color(if line.warn { warn } else { foreground })
                .when(line.title, |label| label.font_weight(FontWeight::SEMIBOLD))
        }))
}

/// The card's menu: `choices`, the open one checked, then
/// [`NEW_WORKSPACE_ITEM`] and [`WORKSPACES_ITEM`]. Each item's text is a
/// `Label` with the item's id.
fn card_menu(menu: PopupMenu, choices: Vec<CardChoiceVm>, root: &WeakEntity<AppRoot>) -> PopupMenu {
    let menu = choices.into_iter().fold(menu, |menu, choice| {
        let id = workspace_choice_id(&choice.id);
        menu.item(
            item(id, choice.name)
                .checked(choice.checked)
                .on_click(choose(root, Choice::Open(choice.id))),
        )
    });
    menu.separator()
        .item(
            item(NEW_WORKSPACE_ITEM_ID.into(), NEW_WORKSPACE_ITEM.to_owned())
                .on_click(choose(root, Choice::NewWorkspace)),
        )
        .item(
            item(WORKSPACES_ITEM_ID.into(), WORKSPACES_ITEM.to_owned())
                .on_click(choose(root, Choice::Page)),
        )
}

/// A menu item reading `text`, in a `Label` with id `id`.
fn item(id: ElementId, text: String) -> PopupMenuItem {
    let text = SharedString::from(text);
    PopupMenuItem::element(move |_, _| Label::new(text.clone()).id(id.clone()).truncate())
}

/// What a click on a menu item does: `choice`, on the root, once the click
/// and the menu's own update are done.
fn choose(
    root: &WeakEntity<AppRoot>,
    choice: Choice,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let root = root.clone();
    move |_, window, cx| {
        let (root, choice) = (root.clone(), choice.clone());
        tracing::debug!(?choice, "chosen in the Workspace card's menu");
        window.defer(cx, move |window, cx| {
            let _ = root.update(cx, |root, cx| match &choice {
                Choice::Open(id) => root.open_from_card(id, window, cx),
                Choice::NewWorkspace => root.show_page_with_form(window, cx),
                Choice::Page => root.show_page(window, cx),
            });
        });
    }
}
