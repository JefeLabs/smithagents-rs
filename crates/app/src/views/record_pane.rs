//! The right dock's Record panel ([`RecordPanel`]): the detail of the record
//! a tool's table selected ([`ShellState::selected_record`]), as
//! [`record_detail`] reads it with the fields of its resource from the
//! status the model holds. It is visible, and the rail's built-in panes and
//! the Tool panel are not, while the right view is the record
//! ([`RightView::Record`]).
//!
//! From the top, in one column that scrolls: the record's title as the
//! heading, each field as its label over its value, `URL` and `Updated`
//! last, then a button `Other fields` that shows or hides what else the
//! plugin sent, collapsed for each record selected. Every text wraps in the
//! pane's width, so no value widens it; how long each can be is
//! [`crate::detail_vm`]'s.
//!
//! **What opens.** A value is a link only when [`detail_link`] says so: the
//! record's `url` or a `link` field, when it is a web address shown exactly
//! as it opens. A link is a tab stop that a click, Enter or Space opens,
//! through one call, `open_link`, to the platform's opener (the headless
//! test platform records what it is asked to open, and opens nothing).
//! Anything else of a record, links that are not web addresses among them,
//! is drawn as text and opens nothing.
//!
//! **What it offers.** Under the fields and `Other fields`, a row of what
//! the pane can do with the record ([`host_actions`]). Each button asks
//! first, in an alert dialog in the app's own words: Cancel has the focus
//! and is what Enter does, Escape cancels too, and only the question's
//! confirm button sends the request, for what the question named when the
//! button was pressed, whatever is selected by then. A press asks only about
//! the record its button was drawn for. However the question closes, the
//! focus goes back to the button. While a request waits (at most the
//! shell's command timeout) every action's button is disabled, the waiting
//! one loading: one at a time. A refusal is a notification; so is no answer,
//! or a connection that drops while it waits, which also says that what was
//! asked for may still be made.
//!
//! - For a ticket, "Create an intent from this…" ([`create_intent_question`]):
//!   a ticket may have been written by someone else, and the intent has a
//!   model read it, and a repository. A ticket that names its repository is
//!   sent with none, so the daemon makes the intent in that one or refuses;
//!   one that names none goes to the repository the create screen would
//!   preselect, which the question names ([`ticket_repo`]). The answer
//!   opens the Intents pane on the new intent while the pane still shows
//!   that record; an owner who went elsewhere is not pulled away, and a
//!   notification says the intent is in the Intents list.
//! - For a record with a repository and a branch (a pull request, a branch),
//!   "Start an agent from this branch…" ([`start_agent_question`]): what is
//!   checked out is the branch of that name in the repository on the
//!   runtime as it is, its files may be someone else's, and once the agent
//!   is sent a message they can instruct it, on the machine the runtime's
//!   daemon runs on. Once
//!   such a record has stayed the one shown for [`MATCH_REST`] (a selection
//!   the keys move on sooner, or a right dock that shows something else by
//!   then, asks nothing), the pane asks the daemon once (`repo_match`)
//!   whether one of its source repositories has that local branch,
//!   and the button is drawn only once it says so, for that record as it is
//!   shown. Any other answer draws no button and says nothing, and is not
//!   asked again until the record is shown anew or changes, unless no
//!   answer of the daemon's came (no link, a link error, no answer in time):
//!   that one is asked again when the connection returns. A match is never
//!   used for another record, nor for a newer copy whose repository or
//!   branch changed. "Start agent" asks for an idle agent on a new branch
//!   cut from that branch, in the repository the match named: nothing is
//!   fetched and no message is sent. The status says the agent was created;
//!   while the pane still shows that record its chat opens, as soon as the
//!   model has the agent, and otherwise (also when the owner moved on before
//!   the model had it) a notification says it is in the Agents list.
//! - For a repository's record whose own address is one a clone takes, while no
//!   repository on the runtime has that identity and the hosts are known,
//!   "Clone to <runtime>…". It opens a dialog that asks for a folder of the
//!   runtime and clones the record's address into it; the dialog is in the
//!   `clone` module. The clone waits as long as the client does, longer than
//!   the command timeout, in the same slot as the other actions, its button
//!   reading `Cloning <identity>…`; it is sent only while the record still
//!   offers exactly the address the dialog named. Done, a refusal or no answer
//!   is a notification.
//!
//! The actions are in the `actions` module.
//!
//! After them in the same row, "Open agent" and "Open intent" for what the
//! daemon says the record links to: the open agents working in the
//! record's repository on its branch or in its folder, and the intents it
//! was made for. They open at a click and ask nothing first. The pane asks
//! the daemon once the record has stayed the one shown for [`MATCH_REST`]
//! (rows the keys pass over ask nothing), and again when the record as
//! drawn, its resource's fields, or the agents and intents the daemon can
//! link change: an agent that comes, one that closes, an intent that comes.
//! An agent's turn asks nothing. Only agents and intents the app holds are
//! offered, so a closed agent's button goes at once; an answer is drawn only
//! for the record and the copy it was asked for. One agent or intent is a
//! button that opens it; several are the same button with a menu of their
//! names or titles, in the daemon's order. An answer that is a refusal draws
//! nothing and is not asked again; no answer (no link, a link error, no
//! answer in time) draws nothing and is asked again when the connection
//! returns. They are in the `links` module.
//!
//! Under that row, a row of the record's plugin's own actions that apply to
//! its resource and take no input ([`record_actions`]), one button each,
//! labelled by the action and ending in `…` because each opens something
//! first. A remote action's press starts a plan at once and opens its
//! approval sheet: nothing is sent before the sheet's Approve. A local
//! action asks first, in a question that names the action, the plugin and
//! the record and says that the daemon on the shown runtime runs the
//! plugin's command there: Cancel has the focus, Enter and Escape cancel,
//! and with the focus on Run Enter does nothing; only a click or Space
//! starts. An action with an open run on the record opens that run's sheet
//! and starts nothing. While a start waits (at most the shell's command
//! timeout) every button is disabled: one at a time. A press acts on the
//! record its button was drawn for. They are in the `plugin_actions`
//! module, and the starter is [`ActionStarter`].
//!
//! The pane reads the record at every render, so a newer copy
//! ([`ShellState::refresh_selected`]) shows at once; the detail is worked
//! out again only when the record, its fields or the time offset change.

mod actions;
mod clone;
mod links;
mod plugin_actions;

pub use self::clone::{
    CLONE_CANCEL_ID, CLONE_CONFIRM_ID, CLONE_FOLDER_ID, CLONE_HELP_ID, CLONE_SAID_ID,
    CLONE_TITLE_ID,
};

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use chrono::FixedOffset;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, App, AppContext as _, ClickEvent, Context, ElementId, Entity,
    EventEmitter, FocusHandle, Focusable, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, Window,
};
use smithagents_core::plugin::FieldInfo;
use smithagents_theme::native::NativeTheme;

use self::actions::{Command, Match, Opening};
use self::links::Links;
use crate::detail_vm::{
    detail_link, record_detail, DetailFieldVm, DetailValue, DetailVm, OTHER_LABEL,
};
// For the links of the module's doc.
#[cfg(doc)]
use crate::actions_vm::record_actions;
#[cfg(doc)]
use crate::record_actions_vm::{
    create_intent_question, host_actions, start_agent_question, ticket_repo,
};
use crate::shell::RECORD_PANEL;
use crate::shell_state::{ConnectionEvent, RightView, SelectedRecord, ShellServices};
use crate::theme_adapter::{region_paint, region_token_paint, Region};
use crate::views::action_start::ActionStarter;
use crate::views::command_slot::CommandSlot;
use crate::views::pane_heading;

/// Element id of the panel's frame, which holds its focus.
pub const RECORD_PANE_ID: &str = "record-pane";
/// Element id of the heading, the record's title.
pub const RECORD_TITLE_ID: &str = "record-title";
/// Element id of the `Other fields` button, which shows and hides them.
pub const RECORD_OTHER_ID: &str = "record-other";
/// Element id of the other fields' JSON, while shown.
pub const RECORD_OTHER_TEXT_ID: &str = "record-other-text";
/// Element id of the row of the record's host actions, under the fields
/// and `Other fields`.
pub const RECORD_ACTIONS_ID: &str = "record-actions";
/// Element id of the row of the record's plugin's actions, under the host
/// actions' row.
pub const RECORD_PLUGIN_ACTIONS_ID: &str = "record-plugin-actions";
/// The text of the pane's notification (a `Label`), as the agents pane's
/// `NOTICE_ID`.
pub const RECORD_NOTICE_ID: &str = "record-notice";
/// The question's title, text and buttons.
pub const CREATE_INTENT_TITLE_ID: &str = "record-create-intent-title";
pub const CREATE_INTENT_DESCRIPTION_ID: &str = "record-create-intent-description";
pub const CREATE_INTENT_CANCEL_ID: &str = "record-create-intent-cancel";
pub const CREATE_INTENT_CONFIRM_ID: &str = "record-create-intent-confirm";
/// The start's question: its title, text and buttons.
pub const START_AGENT_TITLE_ID: &str = "record-start-agent-title";
pub const START_AGENT_DESCRIPTION_ID: &str = "record-start-agent-description";
pub const START_AGENT_CANCEL_ID: &str = "record-start-agent-cancel";
pub const START_AGENT_CONFIRM_ID: &str = "record-start-agent-confirm";
const RECORD_SCROLL_ID: &str = "record-scroll";

/// How long a record that offers a start stays the record shown before the
/// pane asks the daemon its match: a selection that moves on sooner, as the
/// arrow keys move it over rows, asks nothing.
pub const MATCH_REST: Duration = Duration::from_millis(250);

/// The row of one field: its label and its value, named `<Label>: <value>`.
pub fn record_field_id(key: &str) -> ElementId {
    ElementId::Name(format!("record-field-{key}").into())
}

/// The button of the plugin action `action`: `record-action-<action id>`.
pub fn record_action_id(action: &str) -> ElementId {
    ElementId::Name(format!("record-action-{action}").into())
}

/// The link a field's value is, when it is one.
pub fn record_link_id(key: &str) -> ElementId {
    ElementId::Name(format!("record-link-{key}").into())
}

/// The one place the app opens an address from a record: `address` is what
/// [`detail_link`] returned, which is the text the link shows.
fn open_link(address: &str, cx: &mut App) {
    tracing::debug!("opening a record's link");
    cx.open_url(address);
}

/// Whether `event` is a press a link opens on: a left or middle click, a
/// keyboard click, a tap that is not a long press.
fn opens_a_link(event: &ClickEvent) -> bool {
    match event {
        ClickEvent::Mouse(click) => {
            matches!(click.up.button, MouseButton::Left | MouseButton::Middle)
        }
        ClickEvent::Keyboard(_) => true,
        ClickEvent::Touch(click) => !click.long_press,
    }
}

/// A record by what makes it the same record.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RecordKey {
    plugin: String,
    resource: String,
    id: String,
}

impl RecordKey {
    fn of(record: &SelectedRecord) -> Self {
        Self {
            plugin: record.plugin_id.clone(),
            resource: record.resource.clone(),
            id: record.item.id.clone(),
        }
    }
}

/// The detail last worked out, with what it was worked out from.
struct Drawn {
    record: SelectedRecord,
    fields: Vec<FieldInfo>,
    offset: FixedOffset,
    detail: Rc<DetailVm>,
}

/// The right dock's Record panel.
pub(crate) struct RecordPanel {
    services: ShellServices,
    focus: FocusHandle,
    scroll: ScrollHandle,
    shown: Option<RecordKey>,
    other_open: bool,
    drawn: Option<Drawn>,
    link_focus: HashMap<String, FocusHandle>,
    create_focus: FocusHandle,
    start_focus: FocusHandle,
    clone_focus: FocusHandle,
    command_slot: CommandSlot<(RecordKey, Command)>,
    matched: Option<Match>,
    links: Option<Links>,
    opening: Option<Opening>,
    starter: Entity<ActionStarter>,
    action_focus: HashMap<String, FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl RecordPanel {
    pub(crate) fn new(
        services: ShellServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let starter = cx.new({
            let services = services.clone();
            |cx| ActionStarter::new(services, cx)
        });
        let subscriptions = vec![
            cx.observe_in(&services.plugins, window, |this, _, window, cx| {
                this.sync_record_view(window, cx);
                cx.notify();
            }),
            cx.observe_in(&services.chrome, window, |this, _, window, cx| {
                this.sync_record_view(window, cx);
                cx.notify();
            }),
            cx.observe_in(&services.connection, window, |this, _, window, cx| {
                this.on_connection_changed(window, cx);
            }),
            cx.subscribe_in(
                &services.connection,
                window,
                |this, _, event: &ConnectionEvent, _, cx| {
                    if matches!(event, ConnectionEvent::Dropped) {
                        this.on_connection_dropped(cx);
                    }
                },
            ),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe_in(&services.agents, window, |this, _, window, cx| {
                // The window is the one that is updating: another update of
                // it, for the notification, would find it taken.
                this.open_started(Some(window), cx);
                this.keep_links(window, cx);
                cx.notify();
            }),
            cx.observe_in(&services.intents, window, |this, _, window, cx| {
                this.keep_links(window, cx);
                cx.notify();
            }),
            cx.observe(&starter, |_, _, cx| cx.notify()),
            cx.observe(&services.hosts, |_, _, cx| cx.notify()),
        ];
        let mut panel = Self {
            services,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            shown: None,
            other_open: false,
            drawn: None,
            link_focus: HashMap::new(),
            create_focus: cx.focus_handle(),
            start_focus: cx.focus_handle(),
            clone_focus: cx.focus_handle(),
            command_slot: CommandSlot::new(),
            matched: None,
            links: None,
            opening: None,
            starter,
            action_focus: HashMap::new(),
            _subscriptions: subscriptions,
        };
        panel.sync_record_view(window, cx);
        panel
    }

    fn on_connection_dropped(&mut self, cx: &mut Context<Self>) {
        if self.command_slot.give_up() {
            tracing::warn!("the connection dropped while a record command waited");
        }
        self.opening = None;
        self.drop_asking_match();
        self.drop_asking_links();
        cx.notify();
    }

    fn on_connection_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.services.connection.read(cx).connection() == crate::model::Connection::Connected {
            self.drop_unanswered_match();
            self.drop_unanswered_links();
        }
        self.sync_record_view(window, cx);
        cx.notify();
    }

    fn sync_record_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_detail(cx);
        self.keep_match(window, cx);
        self.keep_links(window, cx);
    }

    fn update_detail(&mut self, cx: &mut Context<Self>) {
        let (record, fields, action_ids) = {
            let plugins_ref = self.services.plugins.read(cx);
            let Some(record) = plugins_ref.selected_record().cloned() else {
                self.drawn = None;
                self.shown = None;
                self.link_focus.clear();
                self.action_focus.clear();
                return;
            };
            let fields = plugins_ref
                .plugins()
                .resource(&record.plugin_id, &record.resource)
                .map_or(&[][..], |resource| resource.fields.as_slice())
                .to_vec();
            let action_ids: Vec<String> = plugins_ref
                .plugins()
                .plugin(&record.plugin_id)
                .map(|plugin| {
                    crate::actions_vm::record_actions(plugin, &record.resource)
                        .into_iter()
                        .map(|action| action.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            (record, fields, action_ids)
        };
        plugin_actions::sync_action_focus(&action_ids, &mut self.action_focus, cx);
        let offset = *self.services.connection.read(cx).now().offset();
        let unchanged = self.drawn.as_ref().is_some_and(|drawn| {
            drawn.record == record && drawn.fields == fields && drawn.offset == offset
        });
        if unchanged {
            return;
        }
        let key = RecordKey::of(&record);
        if self.shown.as_ref() != Some(&key) {
            self.shown = Some(key);
            self.other_open = false;
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        let detail = Rc::new(record_detail(&record.item, &fields, offset));
        let mut linked: Vec<String> = Vec::new();
        for field in &detail.fields {
            if detail_link(&record.item, field, &fields).is_some() {
                linked.push(field.key.clone());
                self.link_focus
                    .entry(field.key.clone())
                    .or_insert_with(|| cx.focus_handle().tab_stop(true));
            }
        }
        self.link_focus.retain(|key, _| linked.contains(key));
        self.drawn = Some(Drawn {
            record,
            fields,
            offset,
            detail,
        });
    }
}

/// The colours one frame of the pane paints with, all from the theme.
struct Paint {
    native: Option<Rc<NativeTheme>>,
    foreground: Hsla,
    muted_foreground: Hsla,
    muted: Hsla,
}

impl Paint {
    /// The right pane's colours: its region's text and its tokens as the
    /// pane reads them, with the pane's surface beside.
    fn new(native: Option<Rc<NativeTheme>>, cx: &App) -> (Self, Hsla) {
        let (surface, foreground) = region_paint(native.as_deref(), Region::RightPane, cx);
        let token = |name: &str| region_token_paint(native.as_deref(), Region::RightPane, name, cx);
        let paint = Self {
            muted_foreground: token("muted-foreground"),
            muted: token("muted"),
            foreground,
            native,
        };
        (paint, surface)
    }
}

/// One field's row: its label over its value; `link`, the address it opens
/// and the link's focus, when it is a link.
fn field_row(
    field: &DetailFieldVm,
    link: Option<(String, FocusHandle)>,
    paint: &Paint,
    cx: &App,
) -> impl IntoElement {
    let name = SharedString::from(format!("{}: {}", field.label, field.value.text()));
    v_flex()
        .id(record_field_id(&field.key))
        .role(Role::Group)
        .test_support()
        .aria_label(name)
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .gap_0p5()
        .px_3()
        .py_1()
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_xs()
                .text_color(paint.muted_foreground)
                .child(SharedString::from(field.label.clone())),
        )
        .child(value_element(field, link, paint, cx))
}

fn value_element(
    field: &DetailFieldVm,
    link: Option<(String, FocusHandle)>,
    paint: &Paint,
    cx: &App,
) -> AnyElement {
    match (&field.value, link) {
        (DetailValue::Text(_), Some((address, focus))) => {
            let shown = SharedString::from(address.clone());
            div()
                .id(record_link_id(&field.key))
                .role(Role::Link)
                .test_support()
                .aria_label(shown.clone())
                .track_focus(&focus)
                .w_full()
                .min_w_0()
                .text_sm()
                .underline()
                .cursor_pointer()
                .text_color(paint.foreground)
                .on_click(move |event, _, cx| {
                    if opens_a_link(event) {
                        open_link(&address, cx);
                    }
                })
                .child(shown)
                .into_any_element()
        }
        (DetailValue::Text(text), None) => div()
            .w_full()
            .min_w_0()
            .text_sm()
            .child(SharedString::from(text.clone()))
            .into_any_element(),
        (DetailValue::Chip { label, token }, _) => h_flex()
            .w_full()
            .min_w_0()
            .child(chip(
                label,
                region_token_paint(paint.native.as_deref(), Region::RightPane, token, cx),
                paint.muted,
            ))
            .into_any_element(),
        (DetailValue::Chips(chips), _) => h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap_1()
            .children(
                chips
                    .iter()
                    .map(|label| chip(label, paint.muted_foreground, paint.muted)),
            )
            .into_any_element(),
    }
}

/// A chip: at most the pane's width, its text cut with an ellipsis.
fn chip(label: &str, color: Hsla, background: Hsla) -> impl IntoElement {
    div()
        .min_w_0()
        .max_w_full()
        .px_1()
        .rounded_sm()
        .text_xs()
        .bg(background)
        .text_color(color)
        .truncate()
        .child(SharedString::from(label.to_owned()))
}

impl BasePanel for RecordPanel {
    fn panel_name(&self) -> &'static str {
        RECORD_PANEL
    }

    /// Drawn only while the right view is the record, so the dock's group
    /// has one visible panel and draws no tab bar.
    fn visible(&self, cx: &App) -> bool {
        self.services.chrome.read(cx).right_view(cx) == RightView::Record
    }

    /// The dock is locked to the shell's layout; its panels never close.
    fn closable(&self, _: &App) -> bool {
        false
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for RecordPanel {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(RECORD_PANEL.into())
    }

    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        RECORD_PANEL
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }

    /// The pane draws its own heading.
    fn title_bar(&self, _: &App) -> bool {
        false
    }
}

impl EventEmitter<PanelEvent> for RecordPanel {}

impl Focusable for RecordPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for RecordPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).shared_native_theme();
        let (paint, surface) = Paint::new(native, cx);
        let foreground = paint.foreground;
        let frame = v_flex()
            .id(RECORD_PANE_ID)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .bg(surface)
            .text_color(foreground);
        let Some(drawn) = self.drawn.as_ref() else {
            return frame;
        };
        let detail = &drawn.detail;
        let mut rows: Vec<AnyElement> = Vec::with_capacity(detail.fields.len());
        for field in &detail.fields {
            let link = detail_link(&drawn.record.item, field, &drawn.fields).and_then(|address| {
                self.link_focus
                    .get(&field.key)
                    .map(|focus| (address, focus.clone()))
            });
            rows.push(field_row(field, link, &paint, cx).into_any_element());
        }
        let open = self.other_open;
        let other = detail.other.clone().map(|json| {
            let json = SharedString::from(json);
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .px_3()
                .py_2()
                .child(
                    Button::new(RECORD_OTHER_ID)
                        .label(OTHER_LABEL)
                        .ghost()
                        .small()
                        .icon(
                            Icon::new(if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .text_color(paint.muted_foreground),
                        )
                        .accessibility_label(OTHER_LABEL)
                        .aria_expanded(open)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.other_open = !this.other_open;
                            cx.notify();
                        })),
                )
                .when(open, |this| {
                    this.child(
                        div()
                            .id(RECORD_OTHER_TEXT_ID)
                            .test_support()
                            .aria_label(json.clone())
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .text_xs()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(json),
                    )
                })
        });
        let actions = self.actions_row(&drawn.record, &drawn.fields, cx);
        let plugin_actions = plugin_actions::row(
            &self.services.plugins,
            &self.starter,
            &self.action_focus,
            &drawn.record,
            cx,
        );
        frame.child(
            v_flex()
                .id(RECORD_SCROLL_ID)
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(
                    pane_heading(RECORD_TITLE_ID, detail.title.clone(), foreground)
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .pt_3()
                        .pb_2(),
                )
                .children(rows)
                .children(other)
                .children(actions)
                .children(plugin_actions),
        )
    }
}
