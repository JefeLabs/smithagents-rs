//! The Record panel's host actions: the row of buttons under the fields,
//! the question each asks first, the request it sends and what the pane
//! says of the answer. What each action offers is the module doc of
//! [`super`].

use futures::channel::oneshot;
use futures::future::{select, Either};
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{
    h_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Task, TestSupportExt as _, WeakEntity, Window,
};
use smithagents_client::ClientError;
use smithagents_core::intent::{Intent, RecordIntentRequest};
use smithagents_core::plugin::{FieldInfo, RecordRef};

use super::{
    RecordKey, RecordPanel, CREATE_INTENT_CANCEL_ID, CREATE_INTENT_CONFIRM_ID,
    CREATE_INTENT_DESCRIPTION_ID, CREATE_INTENT_TITLE_ID, RECORD_ACTIONS_ID, RECORD_NOTICE_ID,
};
use crate::intent_vm::{default_repo, intent_error_text};
use crate::link::LinkError;
use crate::record_actions_vm::{
    create_intent_question, host_action_id, host_actions, HostAction, CREATE_INTENT_CONFIRM_LABEL,
    CREATE_INTENT_LABEL, CREATE_INTENT_SILENT_TEXT, CREATE_INTENT_TITLE, INTENT_CREATED_TEXT,
    INTENT_CREATED_TITLE,
};
use crate::shell_state::{RightView, SelectedRecord};
use crate::tools_vm::{plugin_name, shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::views::answered;
use crate::views::question::{self, Question};

/// The title of the notification of a create that failed.
const CREATE_FAILED_TITLE: &str = "Could not create the intent";

/// An intent asked of the daemon, waiting for its answer.
pub(super) struct Creating {
    /// The record it was asked for: only while the pane still shows it does
    /// the answer open the intent.
    record: RecordKey,
    /// Ends the wait at once, as when no answer comes: the connection
    /// dropped.
    pub(super) give_up: Option<oneshot::Sender<()>>,
    /// The wait; dropping it gives the create up.
    _wait: Task<()>,
}

impl RecordPanel {
    /// "Create an intent from this…" on the detail of `drawn`, the record
    /// the button was drawn for: asks first, about that record, which is the
    /// one "Create intent" then sends. Nothing while a create waits, nor when
    /// the selection moved on before a frame showed it.
    fn ask_to_create_intent(
        &mut self,
        drawn: &RecordKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.creating.is_some() {
            return;
        }
        let asked = {
            let state = self.state.read(cx);
            let plugins = state.model().plugins();
            let shown = state
                .selected_record()
                .filter(|record| RecordKey::of(record) == *drawn);
            if shown.is_none() {
                tracing::debug!("the record changed since its button was drawn; nothing asked");
            }
            shown.map(|record| {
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
                notify_failure(CREATE_INTENT_SILENT_TEXT, window, cx);
            }
            Some(Ok(intent)) => {
                let shown = self.shows(&creating.record, cx) && self.focus.is_rendered(window);
                tracing::debug!(intent = %intent.id, shown, "intent created from a record");
                if shown {
                    self.state
                        .update(cx, |state, cx| state.open_intent(intent.id, cx));
                } else {
                    notify(
                        NotificationType::Success,
                        INTENT_CREATED_TITLE,
                        INTENT_CREATED_TEXT,
                        window,
                        cx,
                    );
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
    pub(super) fn actions_row(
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
            .on_click(cx.listener({
                let drawn = record.clone();
                move |this, _, window, cx| this.ask_to_create_intent(&drawn, window, cx)
            }))
            .into_any_element()
    }
}

/// Asks first ([`question::ask`], which holds the question's rules): the
/// title, `text`, then Cancel (focused, and what Enter does) and "Create
/// intent", the only way to send the request, for `record`, the record the
/// question names, whatever is selected by then.
fn confirm_create_intent(
    pane: WeakEntity<RecordPanel>,
    text: SharedString,
    record: RecordRef,
    window: &mut Window,
    cx: &mut App,
) {
    let asked = Question {
        title_id: CREATE_INTENT_TITLE_ID,
        title: CREATE_INTENT_TITLE.into(),
        description_id: CREATE_INTENT_DESCRIPTION_ID,
        description: text,
        cancel_id: CREATE_INTENT_CANCEL_ID,
        confirm_id: CREATE_INTENT_CONFIRM_ID,
        confirm: CREATE_INTENT_CONFIRM_LABEL.into(),
    };
    question::ask(
        asked,
        move |window, cx| {
            let record = record.clone();
            let _ = pane.update(cx, |pane, cx| pane.create_intent(record, window, cx));
        },
        window,
        cx,
    );
}

/// The pane's notifications replace each other rather than stack.
struct RecordNotice;

/// A create that failed: [`notify`] "Could not create the intent" over
/// `text`.
fn notify_failure(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    notify(
        NotificationType::Error,
        CREATE_FAILED_TITLE,
        text,
        window,
        cx,
    );
}

/// A transient notification of `kind`, `title` over `text`, a [`Label`]
/// with id [`RECORD_NOTICE_ID`] (readable by assistive technology and by
/// tests), as the agents pane shows one.
fn notify(
    kind: NotificationType,
    title: &'static str,
    text: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let text: SharedString = text.into();
    window.push_notification(
        Notification::new()
            .id::<RecordNotice>()
            .with_type(kind)
            .title(title)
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
