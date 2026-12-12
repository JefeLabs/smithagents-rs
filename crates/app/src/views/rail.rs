//! The icon rail at the far right edge. Each entry shows its view in a dock;
//! Settings, Feedback and Intents share the right dock, one at a time: the
//! state keeps which one (`ShellState::right_entry`), and
//! `Shell::show_rail_entry` switches it. The Feedback button is a view of its
//! own ([`HoldButton`](crate::views::feedback::HoldButton)): holding it
//! captures.
//!
//! Below the built-in entries, after a divider, the plugins' tools in the
//! daemon's order ([`RailToolVm`]), in a group that scrolls when it does not
//! fit. A tool whose plugin is not ready carries a dot in its mark's token
//! at its top right. `Shell::select_tool` opens a tool in the bottom pane or
//! the right dock.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::component::{v_flex, ActiveTheme as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use smithagents_core::monitor::AlertLevel;
use smithagents_theme::native::NativeTheme;
use smithagents_theme::regions::Part;

use crate::action_runs_vm::changes_button_label;
use crate::alerts_vm::{alerts_button_label, level_token};
use crate::theme_adapter::{part_paint, region_paint, region_token_paint, Region};
use crate::tool_icons::icon_element;
use crate::tools_vm::{tool_button_id, tool_dot_id, RailToolVm};

/// Element id of the rail.
pub const RAIL_ID: &str = "icon-rail";

/// Width of the rail.
pub const RAIL_WIDTH: f32 = 40.;

/// Element id of the rail's group of plugin tools, which scrolls.
pub const RAIL_TOOLS_ID: &str = "rail-tools";

/// The size of the dot on a tool whose plugin is not ready, and its inset
/// from the button's top right corner.
const MARK_SIZE: f32 = 6.;
const MARK_INSET: f32 = 3.;

/// One rail button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RailEntry {
    Settings,
    Feedback,
    Intents,
}

impl RailEntry {
    /// Every entry, top to bottom.
    pub const ALL: &'static [RailEntry] =
        &[RailEntry::Settings, RailEntry::Feedback, RailEntry::Intents];

    /// The tooltip and accessible name.
    pub fn label(self) -> &'static str {
        match self {
            RailEntry::Settings => "Settings",
            RailEntry::Feedback => "Feedback",
            RailEntry::Intents => "Intents",
        }
    }

    /// The element id of the entry's button.
    pub fn element_id(self) -> ElementId {
        match self {
            RailEntry::Settings => "rail-settings".into(),
            RailEntry::Feedback => "rail-feedback".into(),
            RailEntry::Intents => "rail-intents".into(),
        }
    }

    /// The button's icon, from the catalog
    /// [`AppAssets`](crate::assets::AppAssets) serves whole.
    pub fn icon(self) -> IconName {
        match self {
            RailEntry::Settings => IconName::Settings,
            RailEntry::Feedback => IconName::MessageSquarePlus,
            RailEntry::Intents => IconName::Lightbulb,
        }
    }

    /// The dock the entry's view lives in.
    pub fn placement(self) -> DockPlacement {
        match self {
            RailEntry::Settings | RailEntry::Feedback | RailEntry::Intents => DockPlacement::Right,
        }
    }

    /// The name `app-state.json` keeps. Never change one once shipped.
    pub fn as_str(self) -> &'static str {
        match self {
            RailEntry::Settings => "settings",
            RailEntry::Feedback => "feedback",
            RailEntry::Intents => "intents",
        }
    }

    /// The entry [`RailEntry::as_str`] names, or `None` for any other text.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|entry| entry.as_str() == text)
    }
}

/// A ghost button of the rail, drawn selected when `selected`, its fill then
/// `tile` (the Selected tile part). The fill is set only then: a fill set on
/// the button is its normal state's, so set always it would paint every
/// unselected button with the tile.
fn rail_ghost(id: impl Into<ElementId>, selected: bool, tile: Hsla) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .selected(selected)
        .when(selected, |button| button.bg(tile))
}

/// The button the rail draws for `entry`, without its click: an icon in
/// `foreground` on `tile` while `selected`, named and described by the
/// entry's label.
pub(crate) fn rail_button(
    entry: RailEntry,
    selected: bool,
    foreground: Hsla,
    tile: Hsla,
) -> Button {
    rail_ghost(entry.element_id(), selected, tile)
        .icon(Icon::new(entry.icon()).text_color(foreground))
        .tooltip(entry.label())
        .accessibility_label(entry.label())
}

/// A plugin tool's button: its icon in `foreground` on `tile` while
/// selected, named and described by its accessible label, a click calling
/// `on_click`; with its mark's dot in `mark` over its top right corner.
fn tool_button(
    tool: RailToolVm,
    foreground: Hsla,
    tile: Hsla,
    mark: Option<Hsla>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = tool.accessible_label();
    let dot_id = tool_dot_id(&tool.id);
    let button = rail_ghost(tool_button_id(&tool.id), tool.selected, tile)
        .icon(icon_element(&tool.icon, foreground))
        .tooltip(label.clone())
        .accessibility_label(label)
        .on_click(on_click);
    with_dot(button, mark, Some(dot_id))
}

/// `button` over which a dot in `color` sits at the top right corner, while
/// there is a colour: the one mark every button of the rail carries. The dot
/// is named `dot_id` for assistive technology and tests, when one is given.
fn with_dot(button: Button, color: Option<Hsla>, dot_id: Option<ElementId>) -> AnyElement {
    div()
        .relative()
        .flex_none()
        .child(button)
        .when_some(color, |this, color| {
            let dot = div()
                .absolute()
                .top(px(MARK_INSET))
                .right(px(MARK_INSET))
                .size(px(MARK_SIZE))
                .rounded_full()
                .bg(color);
            match dot_id {
                Some(id) => this.child(dot.id(id).test_support()),
                None => this.child(dot),
            }
        })
        .into_any_element()
}

/// Element id of the Changes button.
pub const RAIL_CHANGES_ID: &str = "rail-changes";

/// What the Changes button draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangesButton {
    /// The bottom pane shows Changes.
    pub selected: bool,
    /// How many runs await a decision, as far as they are known: a dot while
    /// above 0.
    pub awaiting: usize,
}

/// The Changes button: its icon in `foreground` on `tile` while selected,
/// named by [`changes_button_label`], with the dot the tools' buttons carry,
/// in `dot`, over its top right corner while `changes.awaiting` is above 0.
fn changes_button(
    changes: ChangesButton,
    foreground: Hsla,
    tile: Hsla,
    dot: Hsla,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = changes_button_label(changes.awaiting);
    let button = rail_ghost(RAIL_CHANGES_ID, changes.selected, tile)
        .icon(Icon::new(IconName::ListChecks).text_color(foreground))
        .tooltip(label.clone())
        .accessibility_label(label)
        .on_click(move |_, window, cx| on_click(window, cx));
    with_dot(button, (changes.awaiting > 0).then_some(dot), None)
}

/// Element id of the Alerts button.
pub const RAIL_ALERTS_ID: &str = "rail-alerts";
/// Element id of the dot on the Alerts button.
pub const RAIL_ALERTS_DOT_ID: &str = "rail-alerts-dot";

/// What the Alerts button draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertsButton {
    /// The bottom pane shows Alerts.
    pub selected: bool,
    /// How many open alerts that are not muted the model holds.
    pub open: usize,
    /// The worst level among them, which gives the dot its token.
    pub tone: Option<AlertLevel>,
}

/// The Alerts button: a bell in `foreground` on `tile` while selected, named
/// by [`alerts_button_label`], with a dot over its top right corner in the
/// token of the worst open alert that is not muted, while there is one.
fn alerts_button(
    alerts: AlertsButton,
    foreground: Hsla,
    tile: Hsla,
    native: Option<&NativeTheme>,
    cx: &App,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = alerts_button_label(alerts.open);
    let button = rail_ghost(RAIL_ALERTS_ID, alerts.selected, tile)
        .icon(Icon::new(IconName::Bell).text_color(foreground))
        .tooltip(label.clone())
        .accessibility_label(label)
        .on_click(move |_, window, cx| on_click(window, cx));
    let dot = alerts
        .tone
        .filter(|_| alerts.open > 0)
        .map(|tone| region_token_paint(native, Region::Rail, level_token(tone), cx));
    with_dot(button, dot, Some(RAIL_ALERTS_DOT_ID.into()))
}

/// Draws the rail. `active` is the entry whose view is on screen (it draws
/// selected, on the Selected tile part); clicking an entry calls
/// `on_select` with it. `feedback` is drawn in place of the plain button
/// for [`RailEntry::Feedback`]. The Changes button follows the entries, and
/// `on_changes` is called by its click; the Alerts button follows it, and
/// `on_alerts` is called by its click. `tools` follow, after a divider,
/// each drawn selected while its pane is on screen; clicking one calls
/// `on_tool` with its full id.
#[allow(clippy::too_many_arguments)]
pub fn rail(
    active: Option<RailEntry>,
    on_select: impl Fn(RailEntry, &mut Window, &mut App) + Clone + 'static,
    feedback: AnyElement,
    changes: ChangesButton,
    on_changes: impl Fn(&mut Window, &mut App) + 'static,
    alerts: AlertsButton,
    on_alerts: impl Fn(&mut Window, &mut App) + 'static,
    tools: Vec<RailToolVm>,
    on_tool: impl Fn(&str, &mut Window, &mut App) + Clone + 'static,
    native: Option<&NativeTheme>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let (surface, foreground) = region_paint(native, Region::Rail, cx);
    let tile = part_paint(native, Part::RailSelectedTile, cx);
    let mut feedback = Some(feedback);
    let has_tools = !tools.is_empty();
    let tool_buttons: Vec<AnyElement> = tools
        .into_iter()
        .map(|tool| {
            let mark = tool
                .mark
                .map(|token| region_token_paint(native, Region::Rail, token, cx));
            let on_tool = on_tool.clone();
            let id = tool.id.clone();
            tool_button(tool, foreground, tile, mark, move |_, window, cx| {
                on_tool(&id, window, cx)
            })
        })
        .collect();
    v_flex()
        .id(RAIL_ID)
        .test_support()
        .flex_none()
        .h_full()
        .w(px(RAIL_WIDTH))
        .items_center()
        .gap_1()
        .py_2()
        .bg(surface)
        .text_color(foreground)
        .children(RailEntry::ALL.iter().filter_map(|&entry| {
            if entry == RailEntry::Feedback {
                return feedback.take();
            }
            let on_select = on_select.clone();
            let button = rail_button(entry, active == Some(entry), foreground, tile)
                .on_click(move |_, window, cx| on_select(entry, window, cx));
            Some(button.into_any_element())
        }))
        .child(changes_button(
            changes,
            foreground,
            tile,
            region_token_paint(native, Region::Rail, "status-warn", cx),
            on_changes,
        ))
        .child(alerts_button(
            alerts, foreground, tile, native, cx, on_alerts,
        ))
        .when(has_tools, |this| {
            this.child(
                div()
                    .flex_none()
                    .my_1()
                    .w(px(RAIL_WIDTH / 2.))
                    .h(px(1.))
                    .bg(theme.border),
            )
            .child(
                div()
                    .id(RAIL_TOOLS_ID)
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .w_full()
                            .items_center()
                            .gap_1()
                            .children(tool_buttons),
                    ),
            )
        })
}
