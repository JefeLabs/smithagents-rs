//! The Workspace card, at the top of the left pane ([`WorkspaceCard`]): the
//! open Workspace and how its connection is, its runtime, a popover with
//! what its runtime reads, and a menu to open another Workspace or the start
//! page.
//!
//! Expanded, the card is two elements. The Workspace's button ([`CARD_ID`])
//! holds the dot, the name and the caret; a press anywhere on it opens the
//! Workspace's menu, and it is named "Workspace <name>, <connected |
//! connecting | not connected>" ([`CardVm::a11y_label`]). The name carries
//! the card's tooltip ([`CARD_NAME_ID`], [`CardVm::tooltip`]), the
//! Workspace's name and its runtime's line, each whole. Under the button,
//! outside it, is the runtime's line ([`CARD_RUNTIME_ID`]): "Runtime: <shown
//! name>" ([`CardVm::runtime_line`]), on one line, named "Runtime: <shown
//! name>, <state>" ([`CardVm::runtime_a11y_label`]). The name and the line,
//! too long for the card, are cut with an ellipsis and never wrap. How
//! another machine is reached is the popover's to say, not the line's.
//! Compact, the card is a marker with the name's initial and the dot
//! ([`CARD_MARKER_ID`]), which is its one keyboard stop and its one node for
//! assistive technology, named "Workspace <name>, Runtime: <shown name>,
//! <state>" ([`CardVm::compact_a11y_label`]). The dot and the popover follow
//! the connection and the path the link took
//! ([`ShellModel::data_path`](crate::model::ShellModel::data_path)): the
//! card observes the shell's state.
//!
//! **The runtime's popover** ([`RUNTIME_INFO_ID`]) says, under the card, top
//! to bottom: the runtime's line, and a named runtime's default under it;
//! the connection's lines ([`CardVm::connection`]: connected, how another
//! machine is reached, on an SSH port-forward why, and on the port-forward
//! the runtime always uses that its daemon still listens for HTTPS when it
//! was started so; not connected, the connection's word and the banner's
//! sentence); then, connected, the daemon's version ([`CardVm::version`]),
//! a held queue's sentence in `status-warn` and the machine's readings
//! ([`ShellState::runtime_info`]), or [`NO_READINGS_TEXT`] before the
//! daemon's status is known. The compact card's popover names the
//! Workspace first. It is built from the shell's state at each frame, so
//! what it shows follows the state while it is open. It shows while the
//! pointer rests on the runtime's line (the compact card itself), after
//! [`OPEN_DELAY`], and until [`CLOSE_DELAY`] after the pointer has left the
//! line and the popover; and while the line (the compact card) has the
//! keyboard's focus. It takes no focus and holds nothing that does. Escape
//! closes it while it shows, wherever the focus is, and does nothing else.
//! It never shows over the card's menu, the start page or the feedback
//! annotator. Its lines after the runtime's line (in the compact card,
//! after the Workspace's name) are also the line's (the marker's)
//! accessible description, each ended with a full stop, so a screen reader
//! hears them with it.
//!
//! The runtime's line is a keyboard stop of its own, outside the button:
//! Tab reaches the Workspace's button, then the line; a `Group` named and
//! described, so a screen reader hears it when the focus comes to it. A
//! press, Enter or Space on it opens nothing, and a press takes no focus.
//!
//! **The Runtime selector.** While the Workspace has two or more runtimes
//! this version can use ([`selector_vm`]), the runtime's line is a menu
//! button in the line's place, under the Workspace's: the shown runtime's
//! dot, its line, a caret and the held queue's mark ([`runtime_selector`]).
//! It is the same element ([`CARD_RUNTIME_ID`]), named and described as the
//! line, with the popover, and a click, Enter or Space opens its menu: one
//! item per runtime, the shown one checked, one this version cannot use
//! disabled ([`runtime_choice_id`]), then [`ADD_RUNTIME_ITEM`]
//! ([`ADD_RUNTIME_ITEM_ID`]) and [`RUNTIMES_ITEM`] ([`RUNTIMES_ITEM_ID`]).
//! The menu is built as it opens, from the root's list. A runtime chosen is
//! shown by [`AppRoot::show_runtime`] alone, on the root after the click, as
//! the Workspace menu's choices are; "Add runtime…" shows the page with the
//! Add form of this Workspace; "Runtimes…" shows the page. The compact card
//! then has a second marker ([`CARD_RUNTIME_MARKER_ID`]) under the
//! Workspace's: the shown runtime's initial, its dot and its queue's mark,
//! which opens the same menu and carries the popover. The Workspace's marker
//! is named for the Workspace alone and has neither. With one usable runtime
//! the card is as the paragraphs above say.
//!
//! **The Sign-ins button** ([`CARD_SIGN_INS_ID`]) is a small ghost button
//! after the runtime's line (or after the Runtime selector), a sibling of it
//! and outside it: hovering it opens neither the runtime's popover nor the
//! selector's menu. It reads `<n> signed out` in `status-warn`, `Signed in`
//! or `Sign-ins` ([`card_button`]), and is not drawn while the connection is
//! down or the daemon has said nothing of its sign-ins. A click, Enter or
//! Space opens the Sign-ins popover ([`SignInsPopover`]) under it, closes
//! the runtime's popover, and gives the popover the keyboard's focus; the
//! focus goes back to the button when the popover closes (Escape, a press
//! outside it, Settings…). Escape through `intercept_keystrokes` closes the
//! question one of its rows asks, if there is one, and else the popover. It
//! never shows over the card's menu, the start page or the feedback
//! annotator, and the compact card has no button. The label of the default
//! program's agents row ends the runtime's line (` · <label>`,
//! [`card_with_sign_ins`]); the runtime's popover starts with the line
//! without it ([`CardVm::plain_runtime_line`]), and while any sign-in counts
//! as signed out the compact card's names end with `, <n> signed out`.
//!
//! While the runtime's queue is held the card carries a dot in
//! `status-warn` ([`CARD_RUNTIME_MARK_ID`]): at the end of the line, or at
//! the compact card's top right; the runtime's names end with ", queue
//! held".
//!
//! A click opens the menu: every Workspace this version opens, by name, the
//! open one checked ([`card_choices`]), then [`NEW_WORKSPACE_ITEM`] and
//! [`WORKSPACES_ITEM`]. The menu is built as it opens, from the root's list
//! as it is then, so a Workspace renamed or removed on the start page shows
//! so. A choice runs on the root after the menu's click (`window.defer`),
//! outside any update of the shell: opening a Workspace drops the shell that
//! draws this card.
//!
//! The shell owns its card and the root keeps only a weak handle on it, to
//! give it the open Workspace anew after a rename
//! ([`WorkspaceCard::set_workspace`]), so the card goes with its shell; it
//! holds the shell's state weakly besides, so it never keeps the state of a
//! shell a switch dropped.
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
use gpui_kit::component::Sizable as _;
use gpui_kit::component::{h_flex, v_flex, ThemeStyled as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, px, Anchor, AnyElement, AnyView, AnyWindowHandle, App, AppContext as _, Bounds,
    ClickEvent, Context, ElementId, Empty, Entity, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window,
};

use super::sign_ins_popover::SignInsPopover;
use crate::app_root::AppRoot;
use crate::engine::{OcclusionGuard, OverlayLayer};
use crate::limits_vm::{RuntimeInfoVm, NO_READINGS_TEXT};
use crate::model::Connection;
use crate::shell_state::{
    AppearanceState, ChromeState, ConnectionState, IntentsState, ShellServices, SignInsState,
    WorkspaceMeta,
};
use crate::sign_ins_vm::{card_button, default_label, signed_out_count, CardButtonVm};
use crate::theme_adapter::{region_paint, token_paint, Region};
use crate::view_models::LeftPaneMode;
use crate::views::agents::status_dot;
use crate::workspace_vm::{
    card_choices, card_dot, card_vm, card_with_sign_ins, selector_vm, workspace_menu, CardChoiceVm,
    CardStatus, CardVm, SelectorRowVm, ADD_RUNTIME_ITEM, NEW_WORKSPACE_ITEM, RUNTIMES_ITEM,
    WORKSPACES_ITEM,
};
use crate::workspaces::{RuntimeId, Workspace, WorkspaceId};

/// Element id of the card's Workspace button, which opens its menu, in both
/// modes.
pub const CARD_ID: &str = "workspace-card";
/// Element id of the card's dot.
pub const CARD_DOT_ID: &str = "workspace-dot";
/// Element id of the expanded card's name, which carries the card's
/// tooltip.
pub const CARD_NAME_ID: &str = "workspace-card-name";
/// Element id of the expanded card's runtime line, under the Workspace's
/// button and outside it: it reads "Runtime: <shown name>".
pub const CARD_RUNTIME_ID: &str = "workspace-card-runtime";
/// Element id of the expanded card's Sign-ins button, after the runtime's
/// line (or the Runtime selector) and outside it.
pub const CARD_SIGN_INS_ID: &str = "workspace-card-sign-ins";
/// Element id of the compact card's square, its keyboard stop.
pub const CARD_MARKER_ID: &str = "workspace-marker";
/// Element id of the mark of a held queue: at the end of the runtime's
/// line, or on the compact card.
pub const CARD_RUNTIME_MARK_ID: &str = "workspace-card-runtime-mark";
/// Element id of the compact pane's runtime marker (two or more usable
/// runtimes).
pub const CARD_RUNTIME_MARKER_ID: &str = "workspace-runtime-marker";
/// Element id of the runtime's popover.
pub const RUNTIME_INFO_ID: &str = "runtime-info";
/// Element id of the Runtime selector's [`ADD_RUNTIME_ITEM`].
pub const ADD_RUNTIME_ITEM_ID: &str = "runtime-menu-add";
/// Element id of the Runtime selector's [`RUNTIMES_ITEM`].
pub const RUNTIMES_ITEM_ID: &str = "runtime-menu-page";
/// Element id of the menu's [`NEW_WORKSPACE_ITEM`].
pub const NEW_WORKSPACE_ITEM_ID: &str = "workspace-menu-new";
/// Element id of the menu's [`WORKSPACES_ITEM`].
pub const WORKSPACES_ITEM_ID: &str = "workspace-menu-page";
/// Element id of the frame the runtime's popover hangs from: the whole card.
const INFO_HOST_ID: &str = "workspace-card-info";
/// Element id of the frame the Sign-ins popover hangs from: the button's
/// own place, which stays drawn while the popover is open.
const SIGN_INS_HOST_ID: &str = "workspace-card-sign-ins-host";
/// Element ids of the kit's buttons around the selector and the runtime
/// marker (they open the selector's menu and are left out of the tree), and
/// of the dot that shows the one connection on either.
const SELECTOR_BUTTON_ID: &str = "workspace-card-runtime-button";
const RUNTIME_MARKER_BUTTON_ID: &str = "workspace-runtime-marker-button";
const RUNTIME_DOT_ID: &str = "workspace-runtime-dot";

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

/// Element id of runtime `key`'s item in the Runtime selector's menu (`key`
/// is [`SelectorRowVm::key`]).
pub fn runtime_choice_id(key: &str) -> ElementId {
    ElementId::Name(format!("runtime-choice-{key}").into())
}

/// What a choice in the card's menu, or the Runtime selector's, asks of the
/// root.
#[derive(Debug, Clone)]
enum Choice {
    Open(WorkspaceId),
    NewWorkspace,
    Page,
    Runtime(RuntimeId),
    AddRuntime,
}

/// The shell's slices a frame of the card draws from, held strongly for the
/// frame.
struct Slices {
    meta: Entity<WorkspaceMeta>,
    conn: Entity<ConnectionState>,
    appearance: Entity<AppearanceState>,
    intents: Entity<IntentsState>,
    chrome: Entity<ChromeState>,
    sign_ins: Entity<SignInsState>,
}

/// The card of one shell's Workspace.
pub struct WorkspaceCard {
    root: WeakEntity<AppRoot>,
    /// The shell's domain slices, held weakly so the card never retains a
    /// closed shell.
    meta: WeakEntity<WorkspaceMeta>,
    connection: WeakEntity<ConnectionState>,
    appearance: WeakEntity<AppearanceState>,
    intents: WeakEntity<IntentsState>,
    chrome: WeakEntity<ChromeState>,
    sign_ins: WeakEntity<SignInsState>,
    fallback_workspace: Workspace,
    /// The runtime of the Workspace the shell shows: the shell is built
    /// again to show another.
    shown: RuntimeId,
    /// The keyboard's stop that shows the runtime's popover: the runtime's
    /// line in the expanded card, the card itself in the compact one.
    info_focus: FocusHandle,
    /// The keyboard's stop of the compact card's Workspace marker while the
    /// runtime has a marker of its own, which then holds `info_focus`.
    workspace_focus: FocusHandle,
    info: InfoState,
    /// The Sign-ins popover's content, and whether and where it shows.
    popover: Entity<SignInsPopover>,
    signs: SignsState,
    /// Where the last frame drew the card's bottom edge: the popover under
    /// it is given the room down to the window's edge, and scrolls beyond.
    card_bottom: Rc<Cell<Pixels>>,
    /// The height the Sign-ins popover is given: what is left of the window
    /// under the card, as the runtime's popover is given.
    signs_room: Rc<Cell<Pixels>>,
    popover_occlusion: Option<OcclusionGuard>,
    _subscriptions: Vec<Subscription>,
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

/// Whether the Sign-ins popover shows, and what it needs of the card.
struct SignsState {
    /// The button opened it and nothing closed it since.
    open: bool,
    /// The window the last frame drew the popover in, if it did.
    shown_in: Option<AnyWindowHandle>,
    occlusion: Option<OcclusionGuard>,
    /// The keyboard's stop of the button, which has the focus again when the
    /// popover closes.
    button_focus: FocusHandle,
    /// The popover's own handle, which has the focus while it is open.
    popover_focus: FocusHandle,
    /// Where the last frame drew the button.
    button_bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl WorkspaceCard {
    /// The card of `workspace`, which shows its runtime `shown`, observing
    /// [`ShellServices`] (`services.meta` is the single source of truth);
    /// its menu's choices go to `root`.
    pub fn new(
        root: WeakEntity<AppRoot>,
        services: ShellServices,
        workspace: Workspace,
        shown: RuntimeId,
        cx: &mut Context<Self>,
    ) -> Self {
        let card = cx.weak_entity();
        // Escape closes the popover first, wherever the focus is, and goes
        // no further: what it would close is under the popover. The Sign-ins
        // popover's Escape closes the question one of its rows asks, if
        // there is one, and else the popover.
        let escape = cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            if key.key != "escape" || key.modifiers.modified() {
                return;
            }
            let shown_here = Some(window.window_handle());
            let _ = card.update(cx, |card, cx| {
                if card.signs.shown_in == shown_here {
                    let popover = card.popover.clone();
                    if !popover.update(cx, |popover, cx| popover.close_question(window, cx)) {
                        card.close_sign_ins(window, cx);
                    }
                    cx.stop_propagation();
                } else if card.info.shown_in == shown_here {
                    card.dismiss_info(cx);
                    cx.stop_propagation();
                }
            });
        });
        let subscriptions = vec![
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.intents, |_, _, cx| cx.notify()),
            cx.observe(&services.chrome, |_, _, cx| cx.notify()),
            cx.observe(&services.sign_ins, |_, _, cx| cx.notify()),
            escape,
        ];
        let button_bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let signs_room: Rc<Cell<Pixels>> = Rc::default();
        let popover = {
            let (card, services) = (cx.weak_entity(), services.clone());
            let (button, room) = (button_bounds.clone(), signs_room.clone());
            cx.new(|cx| SignInsPopover::new(card, services, button, room, cx))
        };
        let popover_focus = popover.read(cx).focus_handle().clone();
        Self {
            meta: services.meta.downgrade(),
            connection: services.connection.downgrade(),
            appearance: services.appearance.downgrade(),
            intents: services.intents.downgrade(),
            chrome: services.chrome.downgrade(),
            sign_ins: services.sign_ins.downgrade(),
            info_focus: cx.focus_handle().tab_stop(true),
            workspace_focus: cx.focus_handle().tab_stop(true),
            info: InfoState::default(),
            popover,
            signs: SignsState {
                open: false,
                shown_in: None,
                occlusion: None,
                button_focus: cx.focus_handle().tab_stop(true),
                popover_focus,
                button_bounds,
            },
            card_bottom: Rc::default(),
            signs_room,
            popover_occlusion: None,
            root,
            fallback_workspace: workspace,
            shown,
            _subscriptions: subscriptions,
        }
    }

    /// The Sign-ins button after the runtime's line, outside it, in the
    /// place the popover hangs from. The place stays drawn, empty, while
    /// there is no button (not connected, or nothing said yet), so the popover
    /// that was open under it stays.
    fn sign_ins_host(
        &self,
        button: Option<CardButtonVm>,
        color: Hsla,
        popover_open: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let bounds = self.signs.button_bounds.clone();
        let trigger = div()
            .relative()
            .w_full()
            .when_some(button, |place, button| {
                // The canvas measures the button itself, not the row's padding
                // around it: a press on the padding is outside the popover.
                let measured = div()
                    .relative()
                    .w_full()
                    .child(
                        Button::new(CARD_SIGN_INS_ID)
                            .ghost()
                            .small()
                            .track_focus(&self.signs.button_focus)
                            .accessibility_label(button.a11y_label)
                            .on_click(
                                cx.listener(|card, _, window, cx| card.toggle_sign_ins(window, cx)),
                            )
                            .child(Label::new(button.text).text_xs().text_color(color)),
                    )
                    .child(
                        canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {})
                            .absolute()
                            .size_full()
                            .top_0()
                            .left_0(),
                    );
                place.px_2().pb_1p5().child(measured)
            });
        Popup::new(SIGN_INS_HOST_ID, trigger)
            .anchor(Anchor::TopLeft)
            .offset(px(INFO_GAP))
            .w_full()
            .when(popover_open, |host| host.content(self.popover.clone()))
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
        self.popover_occlusion = None;
        cx.notify();
    }

    /// The card's menu opened or closed.
    fn menu_changed(&mut self, open: bool, cx: &mut Context<Self>) {
        self.info.menu_open = open;
        if open {
            self.info.hovered = false;
            self.info.timer = None;
            self.popover_occlusion = None;
            self.signs.open = false;
            self.signs.shown_in = None;
            self.signs.occlusion = None;
        }
        cx.notify();
    }

    /// A click, Enter or Space on the Sign-ins button: the popover opens, or
    /// closes.
    fn toggle_sign_ins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.signs.open {
            self.close_sign_ins(window, cx);
            return;
        }
        tracing::debug!("opening the Sign-ins popover");
        // The runtime's popover goes, and stays away while this one shows.
        self.dismiss_info(cx);
        self.signs.open = true;
        let opened = self.popover.clone();
        opened.update(cx, |popover, cx| popover.reset(cx));
        self.signs.popover_focus.focus(window, cx);
        cx.notify();
    }

    /// Closes the Sign-ins popover. The focus goes back to the button when
    /// the popover had it.
    pub(super) fn close_sign_ins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.signs.open {
            return;
        }
        tracing::debug!("closing the Sign-ins popover");
        let had_focus = self.signs.popover_focus.contains_focused(window, cx);
        self.signs.open = false;
        self.signs.shown_in = None;
        self.signs.occlusion = None;
        if had_focus {
            self.signs.button_focus.focus(window, cx);
        }
        cx.notify();
    }

    /// The shell's slices the card draws from, all of them or none (a closed
    /// shell has dropped them).
    fn slices(&self) -> Option<Slices> {
        Some(Slices {
            meta: self.meta.upgrade()?,
            conn: self.connection.upgrade()?,
            appearance: self.appearance.upgrade()?,
            intents: self.intents.upgrade()?,
            chrome: self.chrome.upgrade()?,
            sign_ins: self.sign_ins.upgrade()?,
        })
    }

    /// The height a popover under the card is given: what is left of the
    /// window under the card, and never less than [`INFO_MIN_HEIGHT`].
    fn room_under_card(&self, window: &Window) -> Pixels {
        let room = window.viewport_size().height
            - self.card_bottom.get()
            - px(INFO_GAP + INFO_WINDOW_MARGIN);
        room.max(px(INFO_MIN_HEIGHT))
    }

    /// Settles this frame whether the Sign-ins popover shows: not when
    /// `covered` (the card is compact, or something else has the window),
    /// else while the button opened it. Notes its window for Escape, holds
    /// the engine's occlusion while it shows, and gives it its room. Returns
    /// whether it shows.
    fn sync_sign_ins(&mut self, covered: bool, window: &Window, cx: &App) -> bool {
        if covered {
            self.signs.open = false;
        }
        let open = self.signs.open;
        self.signs.shown_in = open.then(|| window.window_handle());
        if !open {
            self.signs.occlusion = None;
            return false;
        }
        if self.signs.occlusion.is_none() {
            self.signs.occlusion = self
                .root
                .upgrade()
                .map(|root| root.read(cx).engine().occlude(OverlayLayer::Popover));
        }
        self.signs_room.set(self.room_under_card(window));
        true
    }

    /// What the card's menu tells the card when it opens or closes.
    fn menu_listener(&self, cx: &Context<Self>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let card = cx.weak_entity();
        move |open, window, cx| {
            let open = *open;
            crate::views::overlay::set_menu_occluded(open, window, cx);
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
        let Some(Slices {
            meta,
            conn,
            appearance,
            intents,
            chrome,
            sign_ins,
        }) = self.slices()
        else {
            // Nothing is drawn: Escape is no longer the popover's.
            self.info.shown_in = None;
            self.popover_occlusion = None;
            self.signs.shown_in = None;
            self.signs.occlusion = None;
            return Empty.into_any_element();
        };
        let (vm, info, mode, native, sign_ins_button) = {
            let meta = meta.read(cx);
            let workspace = meta.workspace().unwrap_or(&self.fallback_workspace);
            let conn = conn.read(cx);
            let banner = conn.banner(cx);
            let connected = conn.connection() == Connection::Connected;
            let overview = sign_ins.read(cx).sign_ins().filter(|_| connected);
            let info = intents.read(cx).runtime_info(conn, overview);
            let held = info.as_ref().is_some_and(|info| info.held.is_some());
            let program = intents
                .read(cx)
                .agent_defaults()
                .map(|defaults| defaults.program)
                .unwrap_or_default();
            let vm = card_with_sign_ins(
                card_vm(
                    workspace,
                    &self.shown,
                    meta.runtime_name(),
                    &conn.connection(),
                    banner.as_ref(),
                    conn.data_path(),
                    held,
                ),
                default_label(overview, program).as_deref(),
                overview.map_or(0, |overview| signed_out_count(overview, &[])),
            );
            (
                vm,
                info,
                chrome.read(cx).left_pane_mode(),
                appearance.read(cx).native_theme(),
                card_button(overview, &[], connected),
            )
        };
        let (surface, foreground) = region_paint(native, Region::LeftPane, cx);
        let token = |name: &str| token_paint(native, name, cx);
        // The Sign-ins button's text, in its tone's token.
        let signs_color = token(
            sign_ins_button
                .as_ref()
                .map_or("muted-foreground", |button| button.tone.token()),
        );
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
        let is_compact = mode == LeftPaneMode::Compact;
        // The Sign-ins popover shows only where its button is, and never
        // over the menu, the start page or the annotator.
        let signs_open = self.sync_sign_ins(
            self.info.menu_open || page_shown || annotating || is_compact,
            window,
            cx,
        );
        let open = (self.info.hovered || focused)
            && !self.info.dismissed
            && !self.info.menu_open
            && !page_shown
            && !annotating
            && !signs_open;
        self.info.shown_in = open.then(|| window.window_handle());
        if open {
            if self.popover_occlusion.is_none() {
                self.popover_occlusion = self
                    .root
                    .upgrade()
                    .map(|root| root.read(cx).engine().occlude(OverlayLayer::Popover));
            }
        } else {
            self.popover_occlusion = None;
        }

        let lines = info_lines(&vm, info.as_ref());
        // The line is described by the popover's lines after its own; the
        // compact marker by every line after the Workspace's name.
        let description = info_description(if is_compact { &lines } else { &lines[1..] });
        let popover = open.then(|| {
            let title = is_compact.then(|| InfoLine::title(vm.name.clone()));
            info_popover(
                title.into_iter().chain(lines).collect(),
                description.clone(),
                self.room_under_card(window),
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
        // The Runtime selector's menu, read as it opens like the card's.
        let selector_root = self.root.clone();
        let selector_menu = move |menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>| {
            let (rows, add_reason) = selector_root
                .upgrade()
                .and_then(|root| {
                    let root = root.read(cx);
                    let workspace = root.list().get(root.open_id())?;
                    let rows = selector_vm(workspace, root.shown_runtime())
                        .map_or_else(Vec::new, |selector| selector.rows);
                    Some((rows, workspace_menu(workspace, root.open_id()).add_reason))
                })
                .unwrap_or_default();
            build_selector_menu(menu, rows, add_reason, &selector_root)
        };
        // A line under the card sets it off from the agents.
        let frame = div()
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(paint.border);
        let card = match (mode, vm.selector.is_some()) {
            (LeftPaneMode::Expanded, several) => {
                let selector_listener = self.menu_listener(cx);
                let line = if several {
                    runtime_selector(
                        &vm,
                        description,
                        &self.info_focus,
                        &paint,
                        selector_menu,
                        selector_listener,
                        window,
                        cx,
                    )
                } else {
                    runtime_line(&vm, description, &self.info_focus, &paint, window, cx)
                        .into_any_element()
                };
                let signs = self.sign_ins_host(sign_ins_button, signs_color, signs_open, cx);
                let button = expanded(vm, &paint)
                    .dropdown_menu_with_anchor(Anchor::TopLeft, menu)
                    .on_open_change(menu_listener);
                v_flex()
                    .w_full()
                    .child(button)
                    .child(line)
                    .child(signs)
                    .into_any_element()
            }
            (LeftPaneMode::Compact, false) => {
                let marker = Marker::workspace_and_runtime(&vm, description);
                marker_button(
                    marker,
                    vm.status,
                    &self.info_focus,
                    &paint,
                    menu,
                    menu_listener,
                    window,
                    cx,
                )
            }
            (LeftPaneMode::Compact, true) => {
                // Two markers: the Workspace's, which names the Workspace
                // alone, and the runtime's, which carries the popover.
                let selector_listener = self.menu_listener(cx);
                let (workspace, runtime) =
                    (Marker::workspace(&vm), Marker::runtime(&vm, description));
                v_flex()
                    .gap_1()
                    .child(marker_button(
                        workspace,
                        vm.status,
                        &self.workspace_focus,
                        &paint,
                        menu,
                        menu_listener,
                        window,
                        cx,
                    ))
                    .child(marker_button(
                        runtime,
                        vm.status,
                        &self.info_focus,
                        &paint,
                        selector_menu,
                        selector_listener,
                        window,
                        cx,
                    ))
                    .into_any_element()
            }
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
        // Workspace's button or the runtime's line.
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

/// The expanded card's Workspace button: the dot, then the name.
fn expanded(vm: CardVm, paint: &Paint) -> Button {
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
                    div()
                        .id(CARD_NAME_ID)
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .tooltip(tooltip_of(vm.tooltip))
                        .child(
                            Label::new(vm.name)
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(paint.foreground)
                                .truncate(),
                        ),
                ),
        )
}

/// The runtime's line of the expanded card, under the Workspace's button
/// and outside it: "Runtime: <shown name>" on one line, where the name
/// starts, cut with an ellipsis, the held queue's mark at its end. A
/// keyboard stop of its own, which shows the popover while the pointer
/// rests on it or it has the focus; a press, Enter or Space on it opens
/// nothing.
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
        // A press does not take the focus.
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .relative()
        .w_full()
        .min_w_0()
        .px_2()
        .pb_1p5()
        .gap_2()
        .items_center()
        // As wide as the button's dot, so the line starts under the name.
        .child(div().flex_none().w(px(CARD_DOT)))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .items_center()
                .child(
                    Label::new(vm.runtime_line.clone())
                        .text_xs()
                        .text_color(paint.muted_foreground)
                        .min_w_0()
                        .truncate(),
                )
                .when(vm.held, |line| line.child(mark(paint.warn))),
        )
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

/// What one marker of the compact card says of itself.
struct Marker {
    /// The kit's button around it, and the square itself.
    button_id: &'static str,
    id: &'static str,
    /// The id of its dot.
    dot_id: &'static str,
    /// The name a screen reader says.
    label: String,
    /// What it is described by (`None`: nothing), and whether it carries the
    /// runtime's popover: both are the runtime's.
    description: Option<String>,
    popover: bool,
    initial: String,
    /// A held queue's mark at its top right.
    held: bool,
}

impl Marker {
    /// The one marker of a card with one usable runtime: the Workspace's
    /// initial, named as the compact card, with the popover and the mark.
    fn workspace_and_runtime(vm: &CardVm, description: String) -> Self {
        Self {
            button_id: CARD_ID,
            id: CARD_MARKER_ID,
            dot_id: CARD_DOT_ID,
            label: vm.compact_a11y_label.clone(),
            description: Some(description),
            popover: true,
            initial: vm.initial.clone(),
            held: vm.held,
        }
    }

    /// The Workspace's marker while the runtime has one of its own: named
    /// for the Workspace alone, with neither the popover nor the mark.
    fn workspace(vm: &CardVm) -> Self {
        Self {
            button_id: CARD_ID,
            id: CARD_MARKER_ID,
            dot_id: CARD_DOT_ID,
            label: vm.a11y_label.clone(),
            description: None,
            popover: false,
            initial: vm.initial.clone(),
            held: false,
        }
    }

    /// The runtime's marker: the shown runtime's initial, its dot and its
    /// queue's mark, with the popover.
    fn runtime(vm: &CardVm, description: String) -> Self {
        Self {
            button_id: RUNTIME_MARKER_BUTTON_ID,
            id: CARD_RUNTIME_MARKER_ID,
            dot_id: RUNTIME_DOT_ID,
            label: vm.compact_runtime_a11y_label.clone(),
            description: Some(description),
            popover: true,
            initial: vm.runtime_initial.clone(),
            held: vm.held,
        }
    }
}

/// One marker of the compact card: the initial on a square, the dot at its
/// corner and, when `marker` says so, a held queue's mark at its top right.
///
/// The square is a keyboard stop (`focus`) and its node for assistive
/// technology: a button named `marker.label` and described by what the
/// marker says. The kit's button around it opens the menu and is left out of
/// the tree, and out of the Tab order: it takes a description only with a
/// tooltip of its own, which would show beside the popover.
#[allow(clippy::too_many_arguments)]
fn marker_button(
    marker: Marker,
    status: CardStatus,
    focus: &FocusHandle,
    paint: &Paint,
    menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    menu_listener: impl Fn(&bool, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &mut Context<WorkspaceCard>,
) -> AnyElement {
    let focused = focus.is_focused(window);
    let hover = cx.listener(|card, hovered: &bool, _, cx| card.trigger_hovered(*hovered, cx));
    let Marker {
        button_id,
        id,
        dot_id,
        label,
        description,
        popover,
        initial,
        held,
    } = marker;
    let marker = div()
        .id(id)
        .role(Role::Button)
        .test_support()
        .track_focus(focus)
        .aria_label(label.clone())
        .when_some(description, |marker, description| {
            marker.aria_description(description)
        })
        .when(popover, |marker| marker.on_hover(hover))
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
                    Label::new(initial)
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(paint.marker_foreground),
                ),
        )
        .when(held, |marker| {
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
                        card_dot(status),
                        MARKER_DOT - 2. * MARKER_DOT_GAP,
                        paint.dot,
                    )
                    .id(dot_id)
                    .test_support(),
                ),
        )
        .when(focused, |marker| marker.focus_ring_style(window, cx));
    Button::new(button_id)
        .ghost()
        .size(px(MARKER_SIZE))
        .p(px(MARKER_INSET))
        .role(RoleOverride::Presentational)
        .tab_stop(false)
        .accessibility_label(label)
        .child(marker)
        .dropdown_menu_with_anchor(Anchor::TopLeft, menu)
        .on_open_change(menu_listener)
        .into_any_element()
}

/// The expanded card's runtime line when the Workspace has two or more
/// runtimes this version can use: a menu button in the line's place. It
/// holds the shown runtime's dot, its line, a caret and, while its queue is
/// held, the mark. The line ([`CARD_RUNTIME_ID`]) is a keyboard stop, named
/// [`CardVm::runtime_a11y_label`] and described by `description`, which
/// shows the popover while the pointer rests on it or it has the focus; a
/// click, Enter or Space opens the menu and a press takes no focus. The
/// kit's button around it opens the menu and is left out of the tree and
/// out of the Tab order, as the compact card's.
#[allow(clippy::too_many_arguments)]
fn runtime_selector(
    vm: &CardVm,
    description: String,
    focus: &FocusHandle,
    paint: &Paint,
    menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    menu_listener: impl Fn(&bool, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &mut Context<WorkspaceCard>,
) -> AnyElement {
    let focused = focus.is_focused(window);
    let line = h_flex()
        .id(CARD_RUNTIME_ID)
        .role(Role::Button)
        .test_support()
        .track_focus(focus)
        .aria_label(vm.runtime_a11y_label.clone())
        .aria_description(description)
        .on_hover(cx.listener(|card, hovered: &bool, _, cx| card.trigger_hovered(*hovered, cx)))
        // A press opens the menu and does not take the focus.
        .on_any_mouse_down(|_, window, _| window.prevent_default())
        .relative()
        .flex_1()
        .min_w_0()
        .gap_2()
        .items_center()
        .child(
            status_dot(card_dot(vm.status), CARD_DOT, paint.dot)
                .id(RUNTIME_DOT_ID)
                .test_support(),
        )
        .child(
            Label::new(vm.runtime_line.clone())
                .text_xs()
                .text_color(paint.muted_foreground)
                .min_w_0()
                .truncate(),
        )
        .when(vm.held, |line| line.child(mark(paint.warn)))
        .when(focused, |line| line.focus_ring_style(window, cx));
    Button::new(SELECTOR_BUTTON_ID)
        .ghost()
        .w_full()
        .h_auto()
        .px_2()
        .pb_1p5()
        .dropdown_caret(true)
        .role(RoleOverride::Presentational)
        .tab_stop(false)
        .accessibility_label(vm.runtime_a11y_label.clone())
        .child(line)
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

/// What the runtime's popover says, top to bottom, under the compact card's
/// Workspace name: the runtime's line and a named runtime's default; the
/// connection's lines; then, connected, the daemon's version, the hold and
/// the readings, or [`NO_READINGS_TEXT`] when there are none yet.
fn info_lines(vm: &CardVm, info: Option<&RuntimeInfoVm>) -> Vec<InfoLine> {
    let mut lines: Vec<InfoLine> = std::iter::once(&vm.plain_runtime_line)
        .chain(&vm.default_name)
        .chain(&vm.connection)
        .chain(&vm.version)
        .cloned()
        .map(InfoLine::plain)
        .collect();
    if vm.status != CardStatus::Connected {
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

/// `lines` on one line for a screen reader: each as drawn, ended with a full
/// stop when it ends with neither a full stop nor an ellipsis, joined by a
/// space. The runtime line's (the compact marker's) accessible description,
/// and the popover's name.
fn info_description(lines: &[InfoLine]) -> String {
    lines
        .iter()
        .map(|line| match line.text.as_str() {
            text if text.ends_with('.') || text.ends_with('…') => text.to_owned(),
            text => format!("{text}."),
        })
        .collect::<Vec<_>>()
        .join(" ")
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

/// The Runtime selector's menu: one item per row (the runtime shown
/// checked, one this version cannot use disabled), then
/// [`ADD_RUNTIME_ITEM`] and [`RUNTIMES_ITEM`]. Each item's text is a `Label`
/// with the item's id. With `add_reason`, [`ADD_RUNTIME_ITEM`] is disabled
/// under that line, as the Workspace menu's is.
fn build_selector_menu(
    menu: PopupMenu,
    rows: Vec<SelectorRowVm>,
    add_reason: Option<&'static str>,
    root: &WeakEntity<AppRoot>,
) -> PopupMenu {
    let menu = rows.into_iter().fold(menu, |menu, row| {
        let entry = item(runtime_choice_id(&row.key), row.label)
            .checked(row.checked)
            .disabled(row.runtime.is_none());
        menu.item(match row.runtime {
            Some(runtime) => entry.on_click(choose(root, Choice::Runtime(runtime))),
            None => entry,
        })
    });
    let menu = menu.separator();
    // Directly above the item it is about.
    let menu = match add_reason {
        Some(reason) => menu.label(reason),
        None => menu,
    };
    menu.item(
        item(ADD_RUNTIME_ITEM_ID.into(), ADD_RUNTIME_ITEM.to_owned())
            .disabled(add_reason.is_some())
            .on_click(choose(root, Choice::AddRuntime)),
    )
    .item(
        item(RUNTIMES_ITEM_ID.into(), RUNTIMES_ITEM.to_owned())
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
        tracing::debug!(
            ?choice,
            "chosen in the Workspace selector or the Runtime selector"
        );
        window.defer(cx, move |window, cx| {
            let _ = root.update(cx, |root, cx| match &choice {
                Choice::Open(id) => root.open_from_card(id, window, cx),
                Choice::NewWorkspace => root.show_page_with_form(window, cx),
                Choice::Page => root.show_page(window, cx),
                Choice::Runtime(id) => root.show_runtime(id, window, cx),
                Choice::AddRuntime => root.show_page_with_add_runtime(window, cx),
            });
        });
    }
}
