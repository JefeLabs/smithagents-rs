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
//! the pane can do with the record ([`host_actions`]): for a ticket,
//! "Create an intent from this…". A ticket is its author's text, and the
//! intent has a model read it, so the button asks first, in an alert dialog
//! in the app's own words ([`create_intent_question`]): Cancel has the focus
//! and is what Enter does, Escape cancels too, and only "Create intent"
//! sends the request, for the record the question named when the button was
//! pressed, whatever is selected by then. However the question closes, the
//! focus goes back to the button. While the request waits (at most the
//! shell's command timeout) the button is disabled: one at a time. The
//! answer opens the Intents pane on the new intent while the pane still
//! shows that record (an owner who went elsewhere is not pulled away; the
//! intent is in the Intents list all the same); a refusal, no answer, or a
//! connection that drops while it waits is a notification.
//!
//! The pane reads the record at every render, so a newer copy
//! ([`ShellState::refresh_selected`]) shows at once; the detail is worked
//! out again only when the record, its fields or the time offset change.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use chrono::FixedOffset;
use futures::channel::oneshot;
use futures::future::{select, Either};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
    WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, App, ClickEvent, Context, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, TestSupportExt as _, WeakEntity, Window,
};
use smithagents_client::ClientError;
use smithagents_core::intent::{Intent, RecordIntentRequest};
use smithagents_core::plugin::{FieldInfo, RecordRef};
use smithagents_theme::native::NativeTheme;

use crate::detail_vm::{
    detail_link, record_detail, DetailFieldVm, DetailValue, DetailVm, OTHER_LABEL,
};
use crate::intent_vm::{default_repo, intent_error_text};
use crate::link::LinkError;
use crate::model::Connection;
use crate::record_actions_vm::{
    create_intent_question, host_action_id, host_actions, HostAction, CREATE_INTENT_CONFIRM_LABEL,
    CREATE_INTENT_LABEL, CREATE_INTENT_TITLE,
};
use crate::shell::RECORD_PANEL;
use crate::shell_state::{RightView, SelectedRecord, ShellState};
use crate::theme_adapter::{region_paint, token_paint, Region};
use crate::tools_vm::{plugin_name, shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::DAEMON_SILENT_TEXT;
use crate::views::{answered, pane_heading};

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
/// The text of the pane's notification (a `Label`), as the agents pane's
/// `NOTICE_ID`.
pub const RECORD_NOTICE_ID: &str = "record-notice";
/// The question's title, text and buttons.
pub const CREATE_INTENT_TITLE_ID: &str = "record-create-intent-title";
pub const CREATE_INTENT_DESCRIPTION_ID: &str = "record-create-intent-description";
pub const CREATE_INTENT_CANCEL_ID: &str = "record-create-intent-cancel";
pub const CREATE_INTENT_CONFIRM_ID: &str = "record-create-intent-confirm";
const RECORD_SCROLL_ID: &str = "record-scroll";

const CANCEL_LABEL: &str = "Cancel";
/// The title of the notification of a create that failed.
const CREATE_FAILED_TITLE: &str = "Could not create the intent";

/// The row of one field: its label and its value, named `<Label>: <value>`.
pub fn record_field_id(key: &str) -> ElementId {
    ElementId::Name(format!("record-field-{key}").into())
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

/// An intent asked of the daemon, waiting for its answer.
struct Creating {
    /// The record it was asked for: only while the pane still shows it does
    /// the answer open the intent.
    record: RecordKey,
    /// Ends the wait at once, as when no answer comes: the connection
    /// dropped.
    give_up: Option<oneshot::Sender<()>>,
    /// The wait; dropping it gives the create up.
    _wait: Task<()>,
}

/// The right dock's Record panel.
pub(crate) struct RecordPanel {
    state: Entity<ShellState>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The record shown last, so that another one starts at the top with
    /// its other fields hidden.
    shown: Option<RecordKey>,
    other_open: bool,
    drawn: Option<Drawn>,
    /// The focus of each field's link, by the field's key: a tab stop of
    /// its own, so the focus a person moves to it can be seen.
    link_focus: HashMap<String, FocusHandle>,
    /// The focus of "Create an intent from this…", which its question gives
    /// back when it closes.
    create_focus: FocusHandle,
    /// The create in flight, if any.
    creating: Option<Creating>,
    /// The connection as last seen, to notice it dropping.
    connection: Connection,
    _observe: Subscription,
}

impl RecordPanel {
    pub(crate) fn new(state: Entity<ShellState>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&state, |this, _, cx| this.on_state_changed(cx));
        Self {
            connection: state.read(cx).model().connection(),
            state,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            shown: None,
            other_open: false,
            drawn: None,
            link_focus: HashMap::new(),
            create_focus: cx.focus_handle(),
            creating: None,
            _observe: observe,
        }
    }

    /// Redraws; when the connection drops while a create waits, gives the
    /// wait up: its answer may never come.
    fn on_state_changed(&mut self, cx: &mut Context<Self>) {
        let connection = self.state.read(cx).model().connection();
        let dropped =
            self.connection == Connection::Connected && connection != Connection::Connected;
        self.connection = connection;
        if dropped {
            if let Some(give_up) = self
                .creating
                .as_mut()
                .and_then(|creating| creating.give_up.take())
            {
                tracing::warn!("the connection dropped while a create waited");
                let _ = give_up.send(());
            }
        }
        cx.notify();
    }

    /// "Create an intent from this…": asks first, about the record shown
    /// now, which is the one "Create intent" then sends. Nothing while a
    /// create waits.
    fn ask_to_create_intent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating.is_some() {
            return;
        }
        let asked = {
            let state = self.state.read(cx);
            let plugins = state.model().plugins();
            state.selected_record().map(|record| {
                let fields = plugins
                    .resource(&record.plugin_id, &record.resource)
                    .map_or(&[][..], |resource| resource.fields.as_slice());
                let plugin = plugin_name(plugins, &record.plugin_id);
                let named = RecordRef {
                    plugin_id: record.plugin_id.clone(),
                    resource: record.resource.clone(),
                    id: record.item.id.clone(),
                };
                let question = create_intent_question(&record.item, fields, &plugin);
                (record.tool_id.clone(), named, question)
            })
        };
        let Some((tool, named, question)) = asked else {
            return;
        };
        // The tool only: a record's id is the plugin's text.
        tracing::debug!(%tool, "create an intent from a record asked");
        // The kit gives the focus back to what had it when the question
        // opened; a press of the mouse does not move it to the button.
        self.create_focus.focus(window, cx);
        confirm_create_intent(cx.entity().downgrade(), question.into(), named, window, cx);
    }

    /// Sends the request for `record`, the record the question named, with
    /// the repository the create screen would preselect, and waits for the
    /// answer at most the shell's command timeout. Nothing while another
    /// create waits.
    fn create_intent(&mut self, record: RecordRef, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating.is_some() {
            tracing::debug!("a create is already in flight");
            return;
        }
        let key = RecordKey {
            plugin: record.plugin_id.clone(),
            resource: record.resource.clone(),
            id: record.id.clone(),
        };
        let (command, timeout) = {
            let state = self.state.read(cx);
            let request = RecordIntentRequest {
                record,
                repo_id: default_repo(state.model().repos(), state.last_repo_id()),
            };
            (
                state
                    .tool_commands()
                    .map(|commands| commands.record_intent(request)),
                state.command_timeout(),
            )
        };
        let Some(command) = command else {
            notify_failure(intent_error_text(&LinkError::NotConnected), window, cx);
            return;
        };
        tracing::debug!("creating an intent from a record");
        let timer = cx.background_executor().timer(timeout);
        let (give_up, given_up) = oneshot::channel();
        let wait = cx.spawn_in(window, async move |this, cx| {
            let answer = match select(Box::pin(answered(command, timer)), given_up).await {
                Either::Left((answer, _)) => answer,
                Either::Right(_) => None,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_create(answer, window, cx)
            });
        });
        self.creating = Some(Creating {
            record: key,
            give_up: Some(give_up),
            _wait: wait,
        });
        cx.notify();
    }

    /// `answer` is `None` when the daemon did not answer in time or the
    /// connection dropped. The intent opens only while the pane still shows
    /// the record it was asked for.
    fn finish_create(
        &mut self,
        answer: Option<Result<Intent, LinkError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(creating) = self.creating.take() else {
            return;
        };
        match answer {
            None => {
                tracing::warn!("the daemon did not answer a create in time");
                notify_failure(DAEMON_SILENT_TEXT, window, cx);
            }
            Some(Ok(intent)) => {
                let shown = self.shows(&creating.record, cx) && self.focus.is_rendered(window);
                tracing::debug!(intent = %intent.id, shown, "intent created from a record");
                if shown {
                    self.state
                        .update(cx, |state, cx| state.open_intent(intent.id, cx));
                }
            }
            Some(Err(e)) => {
                match &e {
                    // The code only: the daemon's message can quote the
                    // record's text.
                    LinkError::Client(ClientError::Api { status, code, .. }) => {
                        tracing::warn!(status, %code, "the daemon refused an intent from a record")
                    }
                    other => tracing::warn!("cannot create an intent from a record: {other}"),
                }
                let text = shown_text(&intent_error_text(&e), MAX_SHOWN_MESSAGE_CHARS);
                notify_failure(text, window, cx);
            }
        }
        cx.notify();
    }

    /// Whether the right dock's view is the detail of `record`.
    fn shows(&self, record: &RecordKey, cx: &App) -> bool {
        let state = self.state.read(cx);
        state.right_view() == RightView::Record
            && state
                .selected_record()
                .is_some_and(|selected| RecordKey::of(selected) == *record)
    }

    /// The row of the record's host actions ([`host_actions`]); `None` when
    /// none applies.
    fn actions_row(
        &self,
        record: &SelectedRecord,
        fields: &[FieldInfo],
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let actions = {
            let state = self.state.read(cx);
            let shape = state
                .model()
                .plugins()
                .resource(&record.plugin_id, &record.resource)
                .and_then(|resource| resource.shape.as_deref());
            host_actions(&record.item, shape, fields)
        };
        if actions.is_empty() {
            return None;
        }
        let key = RecordKey::of(record);
        let buttons = actions.iter().map(|action| match action {
            HostAction::CreateIntent => self.create_intent_button(&key, cx),
        });
        Some(
            h_flex()
                .id(RECORD_ACTIONS_ID)
                .test_support()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap_2()
                .px_3()
                .py_2()
                .children(buttons)
                .into_any_element(),
        )
    }

    /// "Create an intent from this…" on `record`'s detail: disabled while a
    /// create waits (one at a time), and loading while it is this record's.
    fn create_intent_button(&self, record: &RecordKey, cx: &Context<Self>) -> AnyElement {
        let waiting = self.creating.as_ref().map(|creating| &creating.record);
        Button::new(host_action_id(&HostAction::CreateIntent))
            .label(CREATE_INTENT_LABEL)
            .outline()
            .small()
            .track_focus(&self.create_focus)
            .disabled(waiting.is_some())
            .loading(waiting == Some(record))
            .on_click(cx.listener(|this, _, window, cx| this.ask_to_create_intent(window, cx)))
            .into_any_element()
    }

    /// The selected record's detail, worked out again only when the
    /// record, its resource's fields or the offset changed; `None` with no
    /// record selected.
    fn detail(&mut self, cx: &App) -> Option<Rc<DetailVm>> {
        let state = self.state.read(cx);
        let Some(record) = state.selected_record() else {
            self.drawn = None;
            self.shown = None;
            return None;
        };
        let fields = state
            .model()
            .plugins()
            .resource(&record.plugin_id, &record.resource)
            .map_or(&[][..], |resource| resource.fields.as_slice());
        let offset = *state.now().offset();
        if let Some(drawn) = &self.drawn {
            if drawn.record == *record && drawn.fields == fields && drawn.offset == offset {
                return Some(drawn.detail.clone());
            }
        }
        let key = RecordKey::of(record);
        if self.shown.as_ref() != Some(&key) {
            self.shown = Some(key);
            self.other_open = false;
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        let detail = Rc::new(record_detail(&record.item, fields, offset));
        self.drawn = Some(Drawn {
            record: record.clone(),
            fields: fields.to_vec(),
            offset,
            detail: detail.clone(),
        });
        Some(detail)
    }
}

/// The colours one frame of the pane paints with, all from the theme.
struct Paint {
    native: Option<Rc<NativeTheme>>,
    foreground: Hsla,
    muted_foreground: Hsla,
    muted: Hsla,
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
                token_paint(paint.native.as_deref(), token, cx),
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
        self.state.read(cx).right_view() == RightView::Record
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let detail = self.detail(cx);
        let native = self.state.read(cx).shared_native_theme();
        let (surface, foreground) = region_paint(native.as_deref(), Region::RightPane, cx);
        let paint = Paint {
            native: native.clone(),
            foreground,
            muted_foreground: token_paint(native.as_deref(), "muted-foreground", cx),
            muted: token_paint(native.as_deref(), "muted", cx),
        };
        let frame = v_flex()
            .id(RECORD_PANE_ID)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .bg(surface)
            .text_color(foreground);
        let (Some(detail), Some(drawn)) = (detail, self.drawn.as_ref()) else {
            return frame;
        };
        let mut rows: Vec<AnyElement> = Vec::with_capacity(detail.fields.len());
        let mut linked: Vec<&str> = Vec::new();
        for field in &detail.fields {
            let link = detail_link(&drawn.record.item, field, &drawn.fields).map(|address| {
                linked.push(&field.key);
                let focus = self
                    .link_focus
                    .entry(field.key.clone())
                    .or_insert_with(|| cx.focus_handle().tab_stop(true))
                    .clone();
                (address, focus)
            });
            rows.push(field_row(field, link, &paint, cx).into_any_element());
        }
        self.link_focus
            .retain(|key, _| linked.contains(&key.as_str()));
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
                .children(actions),
        )
    }
}

/// Asks first, in the form of the Intents pane's confirmations: the title,
/// `question`, then Cancel (focused, and what Enter does) and "Create
/// intent", the only way to send the request, for `record`, the record the
/// question names, whatever is selected by then. However it closes, the kit
/// gives the focus back to what had it when it opened.
fn confirm_create_intent(
    pane: WeakEntity<RecordPanel>,
    question: SharedString,
    record: RecordRef,
    window: &mut Window,
    cx: &mut App,
) {
    let cancel_focus = cx.focus_handle();
    // The builder runs again whenever the dialog layer rebuilds; focus only
    // on the first run, so a rebuild never steals the focus back.
    let first_build = Rc::new(Cell::new(true));
    window.open_alert_dialog(cx, move |alert, window, cx| {
        if first_build.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let pane = pane.clone();
        let record = record.clone();
        alert
            .title(
                Label::new(CREATE_INTENT_TITLE)
                    .id(CREATE_INTENT_TITLE_ID)
                    .text_color(cx.theme().popover_foreground),
            )
            .description(
                Label::new(question.clone())
                    .id(CREATE_INTENT_DESCRIPTION_ID)
                    .text_color(cx.theme().muted_foreground),
            )
            // Enter dispatches the dialog's `Confirm`, which runs this: here it
            // dismisses, like Cancel. Returning `true` closes the dialog.
            .on_ok(|_, _, _| true)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new(CREATE_INTENT_CANCEL_ID)
                            .label(CANCEL_LABEL)
                            .outline()
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new(CREATE_INTENT_CONFIRM_ID)
                            .label(CREATE_INTENT_CONFIRM_LABEL)
                            .primary()
                            .on_click(move |_, window, cx| {
                                let record = record.clone();
                                let _ = pane
                                    .update(cx, |pane, cx| pane.create_intent(record, window, cx));
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

/// The pane's notifications replace each other rather than stack.
struct RecordNotice;

/// A create that failed: a transient notification, "Could not create the
/// intent" over `text`, a [`Label`] with id [`RECORD_NOTICE_ID`] (readable
/// by assistive technology and by tests), as the agents pane shows one.
fn notify_failure(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let text: SharedString = text.into();
    window.push_notification(
        Notification::new()
            .id::<RecordNotice>()
            .with_type(NotificationType::Error)
            .title(CREATE_FAILED_TITLE)
            .content(move |_, _, cx| {
                Label::new(text.clone())
                    .id(RECORD_NOTICE_ID)
                    .text_sm()
                    .text_color(cx.theme().popover_foreground)
                    .into_any_element()
            }),
        cx,
    );
}
