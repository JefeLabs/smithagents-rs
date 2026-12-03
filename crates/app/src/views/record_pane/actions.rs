//! The Record panel's host actions: the row of buttons under the fields,
//! the question each asks first, the request it sends and what the pane
//! says of the answer; and, for a start, the match the button waits for.
//! What each action offers is the module doc of [`super`].

use futures::channel::oneshot;
use futures::future::{select, Either, LocalBoxFuture};
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{
    h_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, Styled as _, Task, TestSupportExt as _,
    WeakEntity, Window,
};
use smithagents_client::ClientError;
use smithagents_core::agent::{Agent, RepoMatch};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::intent::{Intent, RecordIntentRequest};
use smithagents_core::plugin::{FieldInfo, RecordRef};

use super::{
    RecordKey, RecordPanel, CREATE_INTENT_CANCEL_ID, CREATE_INTENT_CONFIRM_ID,
    CREATE_INTENT_DESCRIPTION_ID, CREATE_INTENT_TITLE_ID, MATCH_REST, RECORD_ACTIONS_ID,
    RECORD_NOTICE_ID, START_AGENT_CANCEL_ID, START_AGENT_CONFIRM_ID, START_AGENT_DESCRIPTION_ID,
    START_AGENT_TITLE_ID,
};
use crate::intent_vm::intent_error_text;
use crate::link::LinkError;
use crate::model::Action;
use crate::record_actions_vm::{
    create_intent_question, host_action_id, host_actions, start_agent_error_text,
    start_agent_question, start_place, ticket_repo, HostAction, AGENT_STARTED_TEXT,
    AGENT_STARTED_TITLE, CREATE_INTENT_CONFIRM_LABEL, CREATE_INTENT_LABEL,
    CREATE_INTENT_SILENT_TEXT, CREATE_INTENT_TITLE, INTENT_CREATED_TEXT, INTENT_CREATED_TITLE,
    START_AGENT_CONFIRM_LABEL, START_AGENT_LABEL, START_AGENT_SILENT_TEXT, START_AGENT_TITLE,
    START_FAILED_TITLE,
};
use crate::shell_state::{RightView, SelectedRecord};
use crate::tools_vm::{plugin_name, shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::StatusMessage;
use crate::views::answered;
use crate::views::question::{self, Question};

/// The title of the notification of a create that failed.
const CREATE_FAILED_TITLE: &str = "Could not create the intent";

/// The command a [`Creating`] waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    CreateIntent,
    StartAgent,
}

/// A command asked of the daemon for a record, waiting for its answer: the
/// pane's one at a time.
pub(super) struct Creating {
    /// The record it was asked for: only while the pane still shows it does
    /// the answer open what was made.
    record: RecordKey,
    /// Which command it waits for: its button is the one loading.
    command: Command,
    /// Ends the wait at once, as when no answer comes: the connection
    /// dropped.
    pub(super) give_up: Option<oneshot::Sender<()>>,
    /// The wait; dropping it gives the command up.
    _wait: Task<()>,
}

/// What a command's answer is handed to, `None` when none came: the pane,
/// with a window to say it in.
type Finish<T> =
    fn(&mut RecordPanel, Option<Result<T, LinkError>>, &mut Window, &mut Context<RecordPanel>);

/// A start the selected record offers: the record, and its repository and
/// branch as [`host_actions`] gives them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Offered {
    record: RecordKey,
    repository: String,
    branch: String,
}

/// What the pane asked the daemon of the record shown, and its answer.
pub(super) struct Match {
    offered: Offered,
    answer: Matched,
}

enum Matched {
    /// Not asked yet: the record has not stayed the one shown for
    /// [`MATCH_REST`]. Dropping the wait drops the ask before it is made.
    Resting { _wait: Task<()> },
    /// Asked, not answered yet. Dropping the wait drops the ask: an answer
    /// that comes after is never used.
    Asking { _wait: Task<()> },
    /// The source repository with that local branch: the button shows.
    Found(RepoId),
    /// No button: the daemon answered that no source repository matched or
    /// that it has no local branch of that name, or refused the read.
    Nothing,
    /// No button, and no answer of the daemon's: no link, a link error, or
    /// no answer in time. Dropped when the connection returns, so the
    /// record is asked again ([`RecordPanel::drop_unanswered_match`]).
    Unanswered,
}

/// An agent started from the record shown, whose chat opens once the model
/// has the agent, while the pane still shows that record.
pub(super) struct Opening {
    agent: AgentId,
    record: RecordKey,
    /// Where to say that the agent is in the Agents list, when the pane no
    /// longer shows the record by then.
    window: AnyWindowHandle,
}

/// A start as its button was drawn: what was offered, and the repository
/// the match answered for it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Start {
    offered: Offered,
    repo_id: RepoId,
}

impl RecordPanel {
    /// "Create an intent from this…" on the detail of `drawn`, the record
    /// the button was drawn for: asks first, about that record, which is the
    /// one "Create intent" then sends. Nothing while a command waits, nor
    /// when the selection moved on before a frame showed it.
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
                // At the press: the repository the question names is the
                // one the request names, whatever changes before Create.
                let repo = ticket_repo(
                    &record.item,
                    fields,
                    state.model().repos(),
                    state.last_repo_id(),
                );
                let question = create_intent_question(&record.item, fields, &plugin, &repo);
                let request = RecordIntentRequest {
                    record: RecordRef {
                        plugin_id: record.plugin_id.clone(),
                        resource: record.resource.clone(),
                        id: record.item.id.clone(),
                    },
                    repo_id: repo.repo_id(),
                };
                (record.tool_id.clone(), request, question)
            })
        };
        let Some((tool, request, question)) = asked else {
            return;
        };
        // The tool only: a record's id is the plugin's text.
        tracing::debug!(%tool, "create an intent from a record asked");
        // The kit gives the focus back to what had it when the question
        // opened; a press of the mouse does not move it to the button.
        self.create_focus.focus(window, cx);
        confirm_create_intent(
            cx.entity().downgrade(),
            question.into(),
            request,
            window,
            cx,
        );
    }

    /// Sends `request`, for the record and the repository the question
    /// named (none when the ticket names its own: [`ticket_repo`]), and
    /// waits for the answer. Nothing while another command waits.
    fn create_intent(
        &mut self,
        request: RecordIntentRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.creating.is_some() {
            tracing::debug!("a create is already in flight");
            return;
        }
        let key = RecordKey {
            plugin: request.record.plugin_id.clone(),
            resource: request.record.resource.clone(),
            id: request.record.id.clone(),
        };
        let command = self
            .state
            .read(cx)
            .tool_commands()
            .map(|commands| commands.record_intent(request));
        let Some(command) = command else {
            notify_failure(intent_error_text(&LinkError::NotConnected), window, cx);
            return;
        };
        tracing::debug!("creating an intent from a record");
        self.wait_for(
            key,
            Command::CreateIntent,
            command,
            Self::finish_create,
            window,
            cx,
        );
    }

    /// Waits for `command`, asked for `record`, at most the shell's command
    /// timeout, raced against the pane's give-up when the connection drops,
    /// and hands its answer to `finish` (`None`: no answer). It is the
    /// pane's one command in flight until then.
    fn wait_for<T: 'static>(
        &mut self,
        record: RecordKey,
        waits_for: Command,
        command: LocalBoxFuture<'static, Result<T, LinkError>>,
        finish: Finish<T>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let timer = cx
            .background_executor()
            .timer(self.state.read(cx).command_timeout());
        let (give_up, given_up) = oneshot::channel();
        let wait = cx.spawn_in(window, async move |this, cx| {
            let answer = match select(Box::pin(answered(command, timer)), given_up).await {
                Either::Left((answer, _)) => answer,
                Either::Right(_) => None,
            };
            let _ = this.update_in(cx, |this, window, cx| finish(this, answer, window, cx));
        });
        self.creating = Some(Creating {
            record,
            command: waits_for,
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
                    other => tracing::warn!(
                        error = %other.logged(),
                        "cannot create an intent from a record"
                    ),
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

    /// The start the selected record offers now ([`host_actions`]), if any.
    fn offered_start(&self, cx: &App) -> Option<Offered> {
        let state = self.state.read(cx);
        let record = state.selected_record()?;
        let resource = state
            .model()
            .plugins()
            .resource(&record.plugin_id, &record.resource);
        let shape = resource.and_then(|resource| resource.shape.as_deref());
        let fields = resource.map_or(&[][..], |resource| resource.fields.as_slice());
        host_actions(&record.item, shape, fields)
            .into_iter()
            .find_map(|action| match action {
                HostAction::StartAgent { repository, branch } => Some(Offered {
                    record: RecordKey::of(record),
                    repository,
                    branch,
                }),
                HostAction::CreateIntent => None,
            })
    }

    /// Drops the kept match, and its wait with it (the rest before the ask,
    /// or the ask), unless it is for the selected record as it is now: not
    /// another record, nor none, nor a newer copy whose repository or branch
    /// changed.
    pub(super) fn drop_stale_match(&mut self, cx: &App) {
        let Some(kept) = &self.matched else {
            return;
        };
        if self.offered_start(cx).as_ref() != Some(&kept.offered) {
            tracing::debug!("the record shown changed; its match is dropped");
            self.matched = None;
        }
    }

    /// Drops a kept match that drew nothing for want of the daemon's answer
    /// ([`Matched::Unanswered`]): the connection is back, and the next frame
    /// that shows the record asks it again.
    pub(super) fn drop_unanswered_match(&mut self) {
        if self
            .matched
            .as_ref()
            .is_some_and(|kept| matches!(kept.answer, Matched::Unanswered))
        {
            tracing::debug!("the connection is back; a record's unanswered match is dropped");
            self.matched = None;
        }
    }

    /// Keeps the match of the record shown: drops one that is for another,
    /// then, when the record offers a start and nothing is kept, waits
    /// [`MATCH_REST`] and asks then ([`Self::ask_match`]), unless the
    /// selection has moved on, or the pane shows something else, by then.
    /// Whatever the daemon answers, it is not asked again until the record
    /// is shown anew or changes.
    pub(super) fn keep_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_stale_match(cx);
        if self.matched.is_some() {
            return;
        }
        let Some(offered) = self.offered_start(cx) else {
            return;
        };
        let rest = cx.background_executor().timer(MATCH_REST);
        let wait = cx.spawn_in(window, async move |this, cx| {
            rest.await;
            let _ = this.update_in(cx, |this, window, cx| this.ask_match(window, cx));
        });
        self.matched = Some(Match {
            offered,
            answer: Matched::Resting { _wait: wait },
        });
    }

    /// The record shown has rested for [`MATCH_REST`]: asks the daemon once
    /// which source repository has its branch (a read), at most the shell's
    /// command timeout. Nothing unless the kept match is still resting, for
    /// the record as it is shown; and while the pane does not show it (the
    /// right dock shows something else, or is closed), the match is dropped
    /// instead, so the next frame that shows the record rests anew.
    fn ask_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_stale_match(cx);
        let Some(offered) = self
            .matched
            .as_ref()
            .filter(|kept| matches!(kept.answer, Matched::Resting { .. }))
            .map(|kept| kept.offered.clone())
        else {
            return;
        };
        if !(self.shows(&offered.record, cx) && self.focus.is_rendered(window)) {
            tracing::debug!("the pane no longer shows the record; its match is not asked");
            self.matched = None;
            return;
        }
        let (command, timeout) = {
            let state = self.state.read(cx);
            (
                state
                    .tool_commands()
                    .map(|commands| commands.repo_match(&offered.repository, &offered.branch)),
                state.command_timeout(),
            )
        };
        let answer = match command {
            Some(command) => {
                // Nothing of the record: its repository and branch are the
                // plugin's text.
                tracing::debug!("asking which repository has a record's branch");
                let timer = cx.background_executor().timer(timeout);
                let wait = cx.spawn(async move |this, cx| {
                    let answer = answered(command, timer).await;
                    let _ = this.update(cx, |this, cx| this.finish_match(answer, cx));
                });
                Matched::Asking { _wait: wait }
            }
            None => Matched::Unanswered,
        };
        self.matched = Some(Match { offered, answer });
    }

    /// The answer of the kept match's ask; `None` when it did not come in
    /// time. Only "a source repository, with the branch" draws the button;
    /// anything else draws none and says nothing. What is not the daemon's
    /// answer (a link error, no answer in time) is [`Matched::Unanswered`].
    fn finish_match(
        &mut self,
        answer: Option<Result<RepoMatch, LinkError>>,
        cx: &mut Context<Self>,
    ) {
        let Some(kept) = self.matched.as_mut() else {
            return;
        };
        if !matches!(kept.answer, Matched::Asking { .. }) {
            return;
        }
        kept.answer = match answer {
            Some(Ok(RepoMatch {
                repo_id: Some(repo_id),
                branch_exists: true,
            })) => Matched::Found(repo_id),
            Some(Ok(_)) => Matched::Nothing,
            Some(Err(e)) => {
                // Neither the message nor the error's text: a failed
                // request's text can hold its address, which holds the
                // record's repository and branch.
                match e {
                    LinkError::Client(ClientError::Api { status, code, .. }) => {
                        tracing::debug!(status, %code, "the daemon refused a record's match");
                        Matched::Nothing
                    }
                    _ => {
                        tracing::debug!("cannot read which repository has a record's branch");
                        Matched::Unanswered
                    }
                }
            }
            None => {
                tracing::debug!("the daemon did not answer a record's match in time");
                Matched::Unanswered
            }
        };
        cx.notify();
    }

    /// The row of the record's host actions ([`host_actions`]) that can be
    /// drawn; `None` when there is none.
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
        let key = RecordKey::of(record);
        let buttons: Vec<AnyElement> = actions
            .into_iter()
            .filter_map(|action| match action {
                HostAction::CreateIntent => Some(self.create_intent_button(&key, cx)),
                HostAction::StartAgent { repository, branch } => {
                    let offered = Offered {
                        record: key.clone(),
                        repository,
                        branch,
                    };
                    self.start_agent_button(offered, cx)
                }
            })
            .collect();
        if buttons.is_empty() {
            return None;
        }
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

    /// Whether `command`, for `record`, is the one waiting.
    fn waits_for(&self, command: Command, record: &RecordKey) -> bool {
        self.creating
            .as_ref()
            .is_some_and(|creating| creating.command == command && creating.record == *record)
    }

    /// "Create an intent from this…" on `record`'s detail: disabled while a
    /// command waits (one at a time), and loading while it is this record's
    /// create.
    fn create_intent_button(&self, record: &RecordKey, cx: &Context<Self>) -> AnyElement {
        Button::new(host_action_id(&HostAction::CreateIntent))
            .label(CREATE_INTENT_LABEL)
            .outline()
            .small()
            .track_focus(&self.create_focus)
            .disabled(self.creating.is_some())
            .loading(self.waits_for(Command::CreateIntent, record))
            .on_click(cx.listener({
                let drawn = record.clone();
                move |this, _, window, cx| this.ask_to_create_intent(&drawn, window, cx)
            }))
            .into_any_element()
    }

    /// "Start an agent from this branch…" for `offered`, drawn only once the
    /// kept match is for exactly that and answered a source repository with
    /// the branch. Disabled while a command waits, and loading while it is
    /// this record's start.
    fn start_agent_button(&self, offered: Offered, cx: &Context<Self>) -> Option<AnyElement> {
        let kept = self.matched.as_ref()?;
        let Matched::Found(repo_id) = kept.answer else {
            return None;
        };
        // A defence only: the frame that draws this button kept the match
        // for the record it draws ([`Self::keep_match`]), so this is never
        // false today. It keeps a later change from drawing a start whose
        // repository was answered for another record.
        if kept.offered != offered {
            return None;
        }
        let loading = self.waits_for(Command::StartAgent, &offered.record);
        let drawn = Start { offered, repo_id };
        Some(
            Button::new(host_action_id(&HostAction::StartAgent {
                repository: drawn.offered.repository.clone(),
                branch: drawn.offered.branch.clone(),
            }))
            .label(START_AGENT_LABEL)
            .outline()
            .small()
            .track_focus(&self.start_focus)
            .disabled(self.creating.is_some())
            .loading(loading)
            .on_click(
                cx.listener(move |this, _, window, cx| this.ask_to_start_agent(&drawn, window, cx)),
            )
            .into_any_element(),
        )
    }

    /// "Start an agent from this branch…" as `drawn`: asks first, about that
    /// record, and "Start agent" then sends what was drawn. Nothing while a
    /// command waits, nor unless the selected record still offers exactly
    /// that start and the kept match is still the one that answered it.
    fn ask_to_start_agent(&mut self, drawn: &Start, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating.is_some() {
            return;
        }
        let still = self.offered_start(cx).as_ref() == Some(&drawn.offered)
            && self.matched.as_ref().is_some_and(|kept| {
                kept.offered == drawn.offered
                    && matches!(kept.answer, Matched::Found(repo_id) if repo_id == drawn.repo_id)
            });
        if !still {
            tracing::debug!(
                "the record or its match changed since its button was drawn; nothing asked"
            );
            return;
        }
        let asked = {
            let state = self.state.read(cx);
            let plugins = state.model().plugins();
            let place = start_place(state.runtime_name(), state.workspace_is_remote());
            state.selected_record().and_then(|record| {
                let resource = plugins.resource(&record.plugin_id, &record.resource)?;
                let shape = resource.shape.as_deref()?;
                let plugin = plugin_name(plugins, &record.plugin_id);
                let question =
                    start_agent_question(&record.item, shape, &resource.fields, &plugin, &place);
                Some((record.tool_id.clone(), question))
            })
        };
        let Some((tool, question)) = asked else {
            return;
        };
        tracing::debug!(%tool, "start an agent from a record's branch asked");
        self.start_focus.focus(window, cx);
        confirm_start_agent(
            cx.entity().downgrade(),
            question.into(),
            drawn.clone(),
            window,
            cx,
        );
    }

    /// Asks the daemon for an idle agent on a new branch cut from `start`'s
    /// branch, in the repository its match named: what the question named,
    /// whatever is selected by then. Nothing while another command waits.
    fn start_agent(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating.is_some() {
            tracing::debug!("a command is already in flight");
            return;
        }
        let command = self.state.read(cx).tool_commands().map(|commands| {
            commands.create_agent_from_branch(start.repo_id, &start.offered.branch)
        });
        let Some(command) = command else {
            let text = start_agent_error_text(&LinkError::NotConnected);
            notify(
                NotificationType::Error,
                START_FAILED_TITLE,
                text,
                window,
                cx,
            );
            return;
        };
        tracing::debug!(repo = %start.repo_id, "starting an agent from a record's branch");
        self.wait_for(
            start.offered.record,
            Command::StartAgent,
            command,
            Self::finish_start,
            window,
            cx,
        );
    }

    /// `answer` is `None` when the daemon did not answer in time or the
    /// connection dropped. The agent's chat opens only while the pane still
    /// shows the record it was asked for; else a notification says where
    /// the agent is.
    fn finish_start(
        &mut self,
        answer: Option<Result<Agent, LinkError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(starting) = self.creating.take() else {
            return;
        };
        match answer {
            None => {
                tracing::warn!("the daemon did not answer a start in time");
                notify(
                    NotificationType::Error,
                    START_FAILED_TITLE,
                    START_AGENT_SILENT_TEXT,
                    window,
                    cx,
                );
            }
            Some(Ok(agent)) => {
                let shown = self.shows(&starting.record, cx) && self.focus.is_rendered(window);
                tracing::debug!(agent = %agent.id, shown, "agent started from a record's branch");
                let text = format!("Agent {} created", agent.name);
                self.state.update(cx, |state, cx| {
                    state.set_status(StatusMessage::info(text), cx)
                });
                if shown {
                    self.opening = Some(Opening {
                        agent: agent.id,
                        record: starting.record,
                        window: window.window_handle(),
                    });
                    self.open_started(Some(window), cx);
                } else {
                    notify(
                        NotificationType::Success,
                        AGENT_STARTED_TITLE,
                        AGENT_STARTED_TEXT,
                        window,
                        cx,
                    );
                }
            }
            Some(Err(e)) => {
                match &e {
                    // The code only, as for a create.
                    LinkError::Client(ClientError::Api { status, code, .. }) => {
                        tracing::warn!(status, %code, "the daemon refused an agent from a record's branch")
                    }
                    other => {
                        tracing::warn!(
                            error = %other.logged(),
                            "cannot start an agent from a record's branch"
                        )
                    }
                }
                let text = start_agent_error_text(&e);
                notify(
                    NotificationType::Error,
                    START_FAILED_TITLE,
                    text,
                    window,
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Opens the chat of the agent started from the record shown once the
    /// model has the agent: its event may come before the answer or after.
    /// When it comes after, the pane may no longer show that record: then no
    /// tab is opened, and a notification says the agent is in the Agents
    /// list, in `window` when the caller has one, else in the window the
    /// start was answered in.
    pub(super) fn open_started(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(id) = self.opening.as_ref().map(|opening| opening.agent) else {
            return;
        };
        let known = self
            .state
            .read(cx)
            .model()
            .agents()
            .iter()
            .any(|agent| agent.id == id);
        if !known {
            return;
        }
        let Some(opening) = self.opening.take() else {
            return;
        };
        if self.shows(&opening.record, cx) {
            tracing::debug!(agent = %id, "opening the chat of an agent started from a record");
            self.state
                .update(cx, |state, cx| state.dispatch(Action::OpenTab(id), cx));
            return;
        }
        tracing::debug!(agent = %id, "the pane no longer shows the record the agent was started from");
        let say = |window: &mut Window, cx: &mut App| {
            notify(
                NotificationType::Success,
                AGENT_STARTED_TITLE,
                AGENT_STARTED_TEXT,
                window,
                cx,
            );
        };
        match window {
            Some(window) => say(window, cx),
            None => {
                let _ = cx.update_window(opening.window, |_, window, cx| say(window, cx));
            }
        }
    }
}

/// Asks first ([`question::ask`], which holds the question's rules): the
/// title, `text`, then Cancel (focused, and what Enter does) and "Create
/// intent", the only way to send `request`, for the record and the
/// repository the question names, whatever is selected by then.
fn confirm_create_intent(
    pane: WeakEntity<RecordPanel>,
    text: SharedString,
    request: RecordIntentRequest,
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
        confirm_ignores_enter: false,
    };
    question::ask(
        asked,
        move |window, cx| {
            let request = request.clone();
            let _ = pane.update(cx, |pane, cx| pane.create_intent(request, window, cx));
        },
        window,
        cx,
    );
}

/// Asks first, as [`confirm_create_intent`] does: "Start agent" is the only
/// way to send the start, for `start`, what the question named, whatever is
/// selected by then.
fn confirm_start_agent(
    pane: WeakEntity<RecordPanel>,
    text: SharedString,
    start: Start,
    window: &mut Window,
    cx: &mut App,
) {
    let asked = Question {
        title_id: START_AGENT_TITLE_ID,
        title: START_AGENT_TITLE.into(),
        description_id: START_AGENT_DESCRIPTION_ID,
        description: text,
        cancel_id: START_AGENT_CANCEL_ID,
        confirm_id: START_AGENT_CONFIRM_ID,
        confirm: START_AGENT_CONFIRM_LABEL.into(),
        confirm_ignores_enter: false,
    };
    question::ask(
        asked,
        move |window, cx| {
            let start = start.clone();
            let _ = pane.update(cx, |pane, cx| pane.start_agent(start, window, cx));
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
