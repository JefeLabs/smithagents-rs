//! The Workspace card, at the top of the left pane ([`WorkspaceCard`]): the
//! open Workspace, where it runs and how its connection is, and a menu to
//! open another Workspace or the start page.
//!
//! Expanded, the card is a button with the dot, the name and, under it, the
//! runtime's line ([`CARD_RUNTIME_ID`]): an element of its own, named
//! "Runtime: <line>" ([`CardVm::runtime_a11y_label`]), that says where the
//! Workspace runs and, for one on another machine while connected, how it is
//! reached (HTTPS or an SSH port-forward). Compact, it is a marker with the
//! name's initial and the dot. In both the accessible label says the name,
//! the line and the connection ([`CardVm::a11y_label`]), and the tooltip
//! names the Workspace, its line and, on an SSH port-forward, why. The dot
//! and the line follow the connection and the path the link took
//! ([`ShellModel::data_path`](crate::model::ShellModel::data_path)): the
//! card observes the shell's state.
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
//! pane's [`status_dot`].

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, Anchor, AnyElement, App, ClickEvent, Context, Div, ElementId, Empty, Entity,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, WeakEntity, Window,
};

use crate::app_root::AppRoot;
use crate::shell_state::ShellState;
use crate::theme_adapter::{region_paint, token_paint, Region};
use crate::view_models::LeftPaneMode;
use crate::views::agents::status_dot;
use crate::workspace_vm::{
    card_choices, card_dot, card_status_of, card_vm_with, CardChoiceVm, CardVm, NEW_WORKSPACE_ITEM,
    WORKSPACES_ITEM,
};
use crate::workspaces::{Workspace, WorkspaceId};

/// Element id of the card: the button that opens its menu, in both modes.
pub const CARD_ID: &str = "workspace-card";
/// Element id of the card's dot.
pub const CARD_DOT_ID: &str = "workspace-dot";
/// Element id of the expanded card's runtime line, under the Workspace's
/// name: its accessible name is "Runtime: <line>".
pub const CARD_RUNTIME_ID: &str = "workspace-card-runtime";
/// Element id of the menu's [`NEW_WORKSPACE_ITEM`].
pub const NEW_WORKSPACE_ITEM_ID: &str = "workspace-menu-new";
/// Element id of the menu's [`WORKSPACES_ITEM`].
pub const WORKSPACES_ITEM_ID: &str = "workspace-menu-page";
/// Element id of the compact card's frame, which carries its tooltip.
const MARKER_ID: &str = "workspace-marker";
/// Element id of the expanded card's frame, which carries its tooltip.
const EXPANDED_ID: &str = "workspace-card-frame";

/// The expanded card's dot, as an agent row's.
const CARD_DOT: f32 = 8.;
/// The compact card's box and its color square, as an agent marker's.
const MARKER_SIZE: f32 = 40.;
const MARKER_INSET: f32 = 4.;
/// The compact card's dot, with its ring in the pane's surface.
const MARKER_DOT: f32 = 12.;
const MARKER_DOT_GAP: f32 = 2.;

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
    _observe: Subscription,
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
        Self {
            _observe: cx.observe(&state, |_, _, cx| cx.notify()),
            state: state.downgrade(),
            root,
            workspace,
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
}

impl Render for WorkspaceCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.state.upgrade() else {
            return Empty.into_any_element();
        };
        let (vm, mode, native) = {
            let state = state.read(cx);
            let status = card_status_of(state.banner().as_ref());
            (
                card_vm_with(&self.workspace, status, state.model().data_path()),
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
        };
        let root = self.root.clone();
        let menu = move |menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>| {
            // Read as the menu opens: the list as it is now.
            let choices = root.upgrade().map_or_else(Vec::new, |root| {
                let root = root.read(cx);
                card_choices(root.list(), root.open_id())
            });
            card_menu(menu, choices, &root)
        };
        // A line under the card sets it off from the agents.
        let frame = div()
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(paint.border);
        match mode {
            LeftPaneMode::Expanded => {
                frame
                    .p_1()
                    .child(with_tooltip(EXPANDED_ID, vm.tooltip.clone()).child(
                        expanded(vm, &paint).dropdown_menu_with_anchor(Anchor::TopLeft, menu),
                    ))
                    .into_any_element()
            }
            LeftPaneMode::Compact => frame
                .flex()
                .justify_center()
                .py_2()
                .child(compact(vm, &paint, menu))
                .into_any_element(),
        }
    }
}

/// The expanded card's button: the dot, then the name over the runtime's
/// line.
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
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            Label::new(vm.name)
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(paint.foreground)
                                .truncate(),
                        )
                        .child(
                            // The runtime's line: an element of its own,
                            // apart from the name.
                            div()
                                .id(CARD_RUNTIME_ID)
                                .role(Role::Group)
                                .test_support()
                                .aria_label(vm.runtime_a11y_label)
                                .child(
                                    Label::new(vm.line)
                                        .text_xs()
                                        .text_color(paint.muted_foreground)
                                        .truncate(),
                                ),
                        ),
                ),
        )
}

/// A frame with the id `id` whose tooltip reads `text`, its lines as they
/// are.
fn with_tooltip(id: &'static str, text: String) -> Stateful<Div> {
    let text = SharedString::from(text);
    div().id(id).tooltip(move |window, cx| {
        let text = text.clone();
        Tooltip::element(move |_, _| Label::new(text.clone())).build(window, cx)
    })
}

/// The compact card: the initial on a square, the dot at its corner, and
/// the card's tooltip.
fn compact(
    vm: CardVm,
    paint: &Paint,
    menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> AnyElement {
    let marker = div()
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
        );
    with_tooltip(MARKER_ID, vm.tooltip)
        .child(
            Button::new(CARD_ID)
                .ghost()
                .size(px(MARKER_SIZE))
                .p(px(MARKER_INSET))
                .accessibility_label(vm.a11y_label)
                .child(marker)
                .dropdown_menu_with_anchor(Anchor::TopLeft, menu),
        )
        .into_any_element()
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
