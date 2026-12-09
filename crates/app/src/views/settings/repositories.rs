//! The Source repositories section: the daemon's repositories and the
//! "Add repository" form.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, AppContext as _, Context, ElementId, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window,
};
use smithagents_core::agent::{AddSourceControl, Repo};
use smithagents_core::feedback::FeedbackSettings;
use smithagents_core::hosts::clone_address;
use smithagents_core::ids::RepoId;

use super::radio_group::{
    caption, next_handle_index, radio_group, sync_focus_handles, OptionVm, Paint,
};
use crate::hosts_vm::{
    clone_error_text, clone_wait, cloning_text, ADDRESS_HELP, ADDRESS_LABEL, ADDRESS_PLACEHOLDER,
    CLONE_LABEL,
};
use crate::link::LinkError;
use crate::shell_state::{
    AppearanceState, ConnectionEvent, ConnectionState, HostsState, IntentsState, ShellServices,
    WorkspaceAgentsState, WorkspaceMeta,
};
use crate::view_models::{
    repo_error_text, repo_matches_sent_path, repo_rows, validate_repo_path_input_in, RepoRowVm,
    ADD_CHOICES, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT, NO_REPOS_TEXT,
};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::workspace_vm::repo_path_label;

/// Element id of the list of repositories.
pub const REPO_LIST_ID: &str = "repo-list";
/// Element id of the hint shown when there is no repository.
pub const REPOS_EMPTY_ID: &str = "repos-empty";
/// Element id of the path field.
pub const REPO_PATH_INPUT_ID: &str = "repo-path";
/// Element id of the line under the path field (a status).
pub const REPO_PATH_ERROR_ID: &str = "repo-path-error";
/// Element id of the "Browse…" button (the native folder picker), drawn for
/// a runtime on this computer only.
pub const BROWSE_REPO_ID: &str = "browse-repo";
/// Element id of the "Add" button.
pub const ADD_REPO_ID: &str = "add-repo";
/// The path field's label and accessible name for a runtime on this
/// computer ([`repo_path_label`]).
pub const REPO_PATH_LABEL: &str = "Repository path";
/// Element id of the label over the path field.
pub const REPO_PATH_LABEL_ID: &str = "repo-path-label";
/// Element id of the add form's choice of source control (a radio group
/// named [`ADD_CHOICES_LABEL`]; its radios are `0..`).
pub const ADD_CHOICES_ID: &str = "repo-add-choices";
pub const ADD_CHOICES_LABEL: &str = "Source control";
/// Element id of the clone's address field, drawn with the clone choice.
pub const ADDRESS_INPUT_ID: &str = "repo-clone-address";
/// Element id of the help under the clone's address field.
pub const ADDRESS_HELP_ID: &str = "repo-clone-address-help";

const TURN_ON_LABEL: &str = "Turn on source control";
const TURN_OFF_LABEL: &str = "Turn off source control";
const TURN_OFF_TITLE: &str = "Turn off source control?";
const TURN_OFF_META_QUESTION: &str =
    "Intents and feedback use this repository. With source control off they can no longer use it. Turn it off?";
pub const TURN_OFF_TITLE_ID: &str = "repo-turn-off-title";
pub const TURN_OFF_DESCRIPTION_ID: &str = "repo-turn-off-description";
pub const TURN_OFF_CANCEL_ID: &str = "repo-turn-off-cancel";
pub const TURN_OFF_CONFIRM_ID: &str = "repo-turn-off-confirm";

pub const REPO_META_ERROR_ID: &str = "repo-meta-error";
pub const META_TAG: &str = "Intents and feedback";
const USE_META_LABEL: &str = "Use for intents and feedback";
pub(super) const PATH_PLACEHOLDER: &str = "/path/to/a/folder";

pub fn repo_row_id(id: RepoId) -> ElementId {
    ElementId::Name(format!("repo-row-{id}").into())
}

pub fn repo_meta_tag_id(id: RepoId) -> ElementId {
    ElementId::Name(format!("repo-meta-{id}").into())
}

pub fn repo_use_meta_id(id: RepoId) -> ElementId {
    ElementId::Name(format!("repo-use-meta-{id}").into())
}

pub fn repo_source_control_id(id: RepoId) -> ElementId {
    ElementId::Name(format!("repo-source-control-{id}").into())
}

/// Element id of the line holding a repository's host (`repo-host-<id>`).
pub fn repo_host_id(id: RepoId) -> ElementId {
    ElementId::Name(format!("repo-host-{id}").into())
}

pub fn repo_switch_id(id: RepoId) -> ElementId {
    ElementId::Name(format!("repo-switch-{id}").into())
}

pub fn repo_switch_error_id(id: RepoId) -> ElementId {
    ElementId::Name(format!("repo-switch-error-{id}").into())
}

struct SentAdd {
    path: PathBuf,
    canonical: Option<PathBuf>,
    known: HashSet<RepoId>,
    cloned: bool,
}

/// The command an add sends, how long it is waited for, and, for a clone, the identity
/// the button says it is cloning.
struct AddCommand {
    future: LocalBoxFuture<'static, Result<Repo, LinkError>>,
    wait: Duration,
    cloning: Option<String>,
}

pub(super) struct RepositoriesSection {
    appearance: Entity<AppearanceState>,
    agents: Entity<WorkspaceAgentsState>,
    intents: Entity<IntentsState>,
    connection: Entity<ConnectionState>,
    meta: Entity<WorkspaceMeta>,
    hosts: Entity<HostsState>,
    path_input: Entity<InputState>,
    address_input: Entity<InputState>,
    add_choice: AddSourceControl,
    add_choice_focus: Vec<FocusHandle>,
    path_error: Option<String>,
    add_slot: CommandSlot<()>,
    /// The identity the clone that runs is cloning; `None` for any other add.
    cloning: Option<String>,
    sent: Option<SentAdd>,
    given_up: Option<SentAdd>,
    browsing: Option<Task<()>>,
    meta_slot: CommandSlot<RepoId>,
    meta_error: Option<String>,
    switch_slot: CommandSlot<RepoId>,
    switch_error: Option<(RepoId, String)>,
    _subscriptions: Vec<Subscription>,
}

impl RepositoriesSection {
    pub(super) fn new(
        services: &ShellServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let appearance = services.appearance.clone();
        let agents = services.agents.clone();
        let intents = services.intents.clone();
        let connection = services.connection.clone();
        let meta = services.meta.clone();
        let hosts = services.hosts.clone();
        let path_input = cx.new(|cx| InputState::new(window, cx).placeholder(PATH_PLACEHOLDER));
        let address_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(ADDRESS_PLACEHOLDER));
        let mut add_choice_focus = Vec::new();
        sync_focus_handles(&mut add_choice_focus, ADD_CHOICES.len(), cx);
        let subscriptions = vec![
            cx.observe(&appearance, |_, _, cx| cx.notify()),
            cx.observe_in(&agents, window, |this, _, window, cx| {
                this.notice_late_add(window, cx);
                cx.notify();
            }),
            cx.observe(&intents, |_, _, cx| cx.notify()),
            cx.observe(&meta, |_, _, cx| cx.notify()),
            cx.observe(&hosts, |_, _, cx| cx.notify()),
            cx.observe(&connection, |_, _, cx| cx.notify()),
            cx.subscribe(&connection, |this, _, event: &ConnectionEvent, cx| {
                if matches!(event, ConnectionEvent::Dropped) {
                    let gave_up = this.add_slot.give_up()
                        | this.meta_slot.give_up()
                        | this.switch_slot.give_up();
                    if gave_up {
                        cx.notify();
                    }
                }
            }),
            cx.subscribe_in(
                &path_input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.submit_repo(window, cx),
                    InputEvent::Change => {
                        if this.path_error.take().is_some() {
                            cx.notify();
                        }
                    }
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            ),
            cx.subscribe_in(
                &address_input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.submit_repo(window, cx),
                    InputEvent::Change => {
                        if this.path_error.take().is_some() {
                            cx.notify();
                        }
                    }
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            ),
        ];
        Self {
            appearance,
            agents,
            intents,
            connection,
            meta,
            hosts,
            path_input,
            address_input,
            add_choice: ADD_CHOICES[0].0,
            add_choice_focus,
            path_error: None,
            add_slot: CommandSlot::new(),
            cloning: None,
            sent: None,
            given_up: None,
            browsing: None,
            meta_slot: CommandSlot::new(),
            meta_error: None,
            switch_slot: CommandSlot::new(),
            switch_error: None,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn focus_path_input(&self, window: &mut Window, cx: &mut App) {
        self.path_input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    fn choose_meta_repo(&mut self, id: RepoId, window: &mut Window, cx: &mut Context<Self>) {
        if self.meta_slot.is_busy() {
            tracing::debug!("a meta repository change is already in flight");
            return;
        }
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            (
                conn.feedback_commands().map(|commands| {
                    commands.set_feedback_settings(FeedbackSettings {
                        meta_repo_id: Some(id),
                    })
                }),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            self.meta_error = Some(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        tracing::debug!(repo = %id, "choosing the meta repository");
        self.meta_error = None;
        self.meta_slot.spawn_in(
            |this| &mut this.meta_slot,
            id,
            timeout,
            command,
            window,
            cx,
            |this, _, outcome, _, cx| {
                match outcome {
                    CommandOutcome::Answered(stored) => {
                        tracing::debug!(?stored, "feedback settings stored");
                    }
                    CommandOutcome::Error(e) => {
                        tracing::warn!(error = %e.logged(), "cannot set the meta repository");
                        this.meta_error = Some(repo_error_text(&e));
                    }
                    CommandOutcome::TimedOut => {
                        tracing::warn!(
                            "the daemon did not answer a meta repository change in time"
                        );
                        this.meta_error = Some(DAEMON_SILENT_TEXT.to_owned());
                    }
                    CommandOutcome::Disconnected => {
                        tracing::warn!(
                            "the connection dropped while a meta repository change waited"
                        );
                        this.meta_error = Some(DAEMON_SILENT_TEXT.to_owned());
                    }
                }
                cx.notify();
            },
        );
    }

    /// The add form's choice `ix` of [`ADD_CHOICES`] is selected; nothing
    /// while an add runs.
    fn choose_add_choice(&mut self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) {
        if self.add_slot.is_busy() {
            return;
        }
        let Some((choice, _)) = ADD_CHOICES.get(ix) else {
            return;
        };
        tracing::debug!(?choice, "source control of the next add chosen");
        self.add_choice = *choice;
        cx.notify();
    }

    fn step_add_choice(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = next_handle_index(
            &self.add_choice_focus,
            self.add_slot.is_busy(),
            forward,
            window,
        ) else {
            return;
        };
        tracing::debug!(choice = "AddSourceControl", next, "radio group arrow key");
        self.add_choice_focus[next].focus(window, cx);
        self.choose_add_choice(next, window, cx);
    }

    fn ask_to_switch(&mut self, id: RepoId, window: &mut Window, cx: &mut Context<Self>) {
        if self.switch_slot.is_busy() {
            tracing::debug!("a source control switch is already in flight");
            return;
        }
        let row = repo_rows(
            self.agents.read(cx).repos(),
            self.intents.read(cx).feedback_settings(),
            self.hosts.read(cx).repo_hosts(),
        )
        .into_iter()
        .find(|row| row.id == id);
        let Some(row) = row else {
            return;
        };
        if row.has_source_control && row.is_meta {
            confirm_turn_off(cx.entity().downgrade(), id, window, cx);
        } else {
            self.switch_source_control(id, !row.has_source_control, window, cx);
        }
    }

    fn switch_source_control(
        &mut self,
        id: RepoId,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.switch_slot.is_busy() {
            return;
        }
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            (
                conn.agent_commands()
                    .map(|commands| commands.set_source_control(id, on)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            self.switch_error = Some((id, NOT_CONNECTED_TEXT.to_owned()));
            cx.notify();
            return;
        };
        tracing::debug!(repo = %id, on, "switching a repository's source control");
        self.switch_error = None;
        self.switch_slot.spawn_in(
            |this| &mut this.switch_slot,
            id,
            timeout,
            command,
            window,
            cx,
            |this, id, outcome, _, cx| {
                match outcome {
                    CommandOutcome::Answered(repo) => {
                        tracing::debug!(repo = %repo.id, plain = repo.is_plain(), "source control switched");
                    }
                    CommandOutcome::Error(e) => {
                        tracing::warn!(
                            repo = %id,
                            error = %e.logged(),
                            "cannot switch the source control"
                        );
                        this.switch_error = Some((id, repo_error_text(&e)));
                    }
                    CommandOutcome::TimedOut => {
                        tracing::warn!(repo = %id, "the daemon did not answer a source control switch in time");
                        this.switch_error = Some((id, DAEMON_SILENT_TEXT.to_owned()));
                    }
                    CommandOutcome::Disconnected => {
                        tracing::warn!("the connection dropped while a source control switch waited");
                        this.switch_error = Some((id, DAEMON_SILENT_TEXT.to_owned()));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Validates the typed path and, if it is acceptable, sends the add.
    fn submit_repo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.add_slot.is_busy() {
            tracing::debug!("an add is already in flight");
            return;
        }
        let raw = self.path_input.read(cx).value();
        let home = self.connection.read(cx).repo_path_home(cx);
        let path = match validate_repo_path_input_in(&raw, home.as_deref()) {
            Ok(path) => path,
            Err(text) => {
                tracing::debug!("repository path refused");
                self.path_error = Some(text.to_owned());
                cx.notify();
                return;
            }
        };
        let choice = self.add_choice;
        let add = match self.add_command(&path, choice, cx) {
            Ok(add) => add,
            Err(text) => {
                self.path_error = Some(text);
                cx.notify();
                return;
            }
        };
        self.remember_sent(path, choice, &add, cx);
        self.cloning = add.cloning;
        self.add_slot.spawn_in(
            |this| &mut this.add_slot,
            (),
            add.wait,
            add.future,
            window,
            cx,
            |this, (), outcome, window, cx| this.finish_add(outcome, window, cx),
        );
    }

    /// Clears what the last add left and records the add about to be sent.
    fn remember_sent(
        &mut self,
        path: PathBuf,
        choice: AddSourceControl,
        add: &AddCommand,
        cx: &App,
    ) {
        if add.cloning.is_some() {
            tracing::debug!("cloning a repository");
        } else {
            tracing::debug!(?choice, "adding a repository");
        }
        self.path_error = None;
        self.given_up = None;
        self.sent = Some(SentAdd {
            known: self
                .agents
                .read(cx)
                .repos()
                .iter()
                .map(|repo| repo.id)
                .collect(),
            path,
            canonical: None,
            cloned: add.cloning.is_some(),
        });
    }

    /// The command that adds the folder `path` as the form says, or the line to show under
    /// the field when it cannot be sent: a clone's address is checked first, with core's
    /// rule and the daemon's own sentences, and a clone is waited for as long as the client
    /// waits for one.
    fn add_command(
        &self,
        path: &Path,
        choice: AddSourceControl,
        cx: &App,
    ) -> Result<AddCommand, String> {
        let conn = self.connection.read(cx);
        let timeout = conn.command_timeout();
        if choice != AddSourceControl::Clone {
            let commands = conn
                .agent_commands()
                .ok_or_else(|| NOT_CONNECTED_TEXT.to_owned())?;
            return Ok(AddCommand {
                future: commands.add_repo(path, choice),
                wait: timeout,
                cloning: None,
            });
        }
        let typed = self.address_input.read(cx).value();
        let address = typed.trim();
        let parsed = clone_address(address).map_err(|refused| refused.sentence().to_owned())?;
        let commands = conn
            .host_commands()
            .ok_or_else(|| NOT_CONNECTED_TEXT.to_owned())?;
        Ok(AddCommand {
            future: commands.clone_repo(path, address),
            wait: clone_wait(timeout),
            cloning: Some(parsed.identity().to_owned()),
        })
    }

    fn finish_add(
        &mut self,
        outcome: CommandOutcome<Repo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cloned = self.cloning.take().is_some();
        match outcome {
            CommandOutcome::TimedOut => {
                tracing::warn!("the daemon did not answer an add in time");
                self.give_up_add(cx);
            }
            CommandOutcome::Disconnected => {
                tracing::warn!("the connection dropped while an add waited");
                self.give_up_add(cx);
            }
            CommandOutcome::Answered(repo) => {
                self.sent = None;
                tracing::debug!(repo = %repo.id, "repository added");
                self.path_error = None;
                self.path_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                if cloned {
                    self.address_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
            }
            CommandOutcome::Error(e) => {
                self.sent = None;
                tracing::warn!(error = %e.logged(), "cannot add the repository");
                self.path_error = Some(if cloned {
                    clone_error_text(&e)
                } else {
                    repo_error_text(&e)
                });
            }
        }
        cx.notify();
    }

    fn give_up_add(&mut self, cx: &App) {
        let remote = self.meta.read(cx).workspace_is_remote();
        self.given_up = self.sent.take().map(|mut sent| {
            if !remote {
                sent.canonical = std::fs::canonicalize(&sent.path).ok();
            }
            sent
        });
        self.path_error = Some(DAEMON_SILENT_TEXT.to_owned());
    }

    fn notice_late_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(given_up) = &self.given_up else {
            return;
        };
        let arrived = self.agents.read(cx).repos().iter().any(|repo| {
            !given_up.known.contains(&repo.id)
                && repo_matches_sent_path(&given_up.path, given_up.canonical.as_deref(), &repo.path)
        });
        if !arrived {
            return;
        }
        tracing::debug!("a given-up add arrived after all");
        if self.path_error.as_deref() == Some(DAEMON_SILENT_TEXT) {
            self.path_error = None;
        }
        let typed = self.path_input.read(cx).value();
        let home = self.connection.read(cx).repo_path_home(cx);
        if validate_repo_path_input_in(&typed, home.as_deref())
            .ok()
            .as_ref()
            == Some(&given_up.path)
        {
            self.path_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            if given_up.cloned {
                self.address_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        self.given_up = None;
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.add_slot.is_busy()
            || self.browsing.is_some()
            || self.meta.read(cx).workspace_is_remote()
        {
            return;
        }
        tracing::debug!("opening the folder picker");
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        self.browsing = Some(cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.browsing = None;
                match picked {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.fill_path(path, window, cx);
                        }
                    }
                    Ok(Ok(None)) | Err(_) => {}
                    Ok(Err(e)) => {
                        tracing::warn!("the folder picker failed");
                        this.path_error = Some(format!("Could not open the folder picker: {e}"));
                    }
                }
                cx.notify();
            });
        }));
    }

    fn fill_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!("folder chosen");
        let text = path.display().to_string();
        self.path_error = None;
        self.path_input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
        });
    }

    /// The add button's label and accessible name: `Cloning <identity>…` while a clone
    /// runs, `Clone` with the clone choice, else `Add` and `Add repository`.
    fn add_button_texts(&self) -> (String, String) {
        match &self.cloning {
            Some(identity) if self.add_slot.is_busy() => {
                let text = cloning_text(identity);
                (text.clone(), text)
            }
            _ if self.add_choice == AddSourceControl::Clone => {
                (CLONE_LABEL.to_owned(), CLONE_LABEL.to_owned())
            }
            _ => ("Add".to_owned(), "Add repository".to_owned()),
        }
    }

    /// The clone's address field, its label and its help.
    fn address_block(&self, adding: bool, paint: &Paint) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap_1p5()
            .child(
                Label::new(ADDRESS_LABEL)
                    .text_xs()
                    .text_color(paint.muted_foreground),
            )
            .child(
                Input::new(&self.address_input)
                    .id(ADDRESS_INPUT_ID)
                    .aria_label(ADDRESS_LABEL)
                    .small()
                    .disabled(adding),
            )
            .child(
                Label::new(ADDRESS_HELP)
                    .id(ADDRESS_HELP_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground),
            )
    }
}

impl Render for RepositoriesSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.appearance.read(cx).native_theme(), cx);
        let rows = repo_rows(
            self.agents.read(cx).repos(),
            self.intents.read(cx).feedback_settings(),
            self.hosts.read(cx).repo_hosts(),
        );
        let adding = self.add_slot.is_busy();
        let (path_label, remote) = {
            let meta = self.meta.read(cx);
            (
                repo_path_label(meta.runtime_name(), meta.workspace_is_remote()),
                meta.workspace_is_remote(),
            )
        };
        let (button_label, button_name) = self.add_button_texts();
        let choosing = self.meta_slot.key().copied();
        let switches = Switches {
            busy: self.switch_slot.key().copied(),
            error: self.switch_error.clone(),
        };
        let choices = ADD_CHOICES
            .iter()
            .map(|(choice, label)| OptionVm {
                label: (*label).to_owned(),
                selected: *choice == self.add_choice,
                id: None,
            })
            .collect();
        v_flex()
            .w_full()
            .gap_3()
            .child(if rows.is_empty() {
                Label::new(NO_REPOS_TEXT)
                    .id(REPOS_EMPTY_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground)
                    .into_any_element()
            } else {
                v_flex()
                    .id(REPO_LIST_ID)
                    .role(Role::List)
                    .test_support()
                    .aria_label("Source repositories")
                    .w_full()
                    .gap_2()
                    .children(
                        rows.into_iter()
                            .map(|row| repo_row(row, choosing, &switches, &paint, cx)),
                    )
                    .into_any_element()
            })
            .when_some(self.meta_error.clone(), |this, text| {
                this.child(
                    div()
                        .id(REPO_META_ERROR_ID)
                        .role(Role::Status)
                        .test_support()
                        .aria_label(text.clone())
                        .text_xs()
                        .text_color(paint.destructive)
                        .child(text),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .gap_1p5()
                    .child(caption("Add repository", &paint))
                    .child(radio_group(
                        ADD_CHOICES_ID,
                        ADD_CHOICES_LABEL,
                        choices,
                        &self.add_choice_focus,
                        adding,
                        &paint,
                        Self::choose_add_choice,
                        Self::step_add_choice,
                        cx,
                    ))
                    .child(
                        Label::new(path_label.clone())
                            .id(REPO_PATH_LABEL_ID)
                            .text_xs()
                            .text_color(paint.muted_foreground),
                    )
                    .child(
                        Input::new(&self.path_input)
                            .id(REPO_PATH_INPUT_ID)
                            .aria_label(path_label)
                            .small()
                            .disabled(adding),
                    )
                    .when(self.add_choice == AddSourceControl::Clone, |this| {
                        this.child(self.address_block(adding, &paint))
                    })
                    .when_some(self.path_error.clone(), |this, text| {
                        this.child(
                            div()
                                .id(REPO_PATH_ERROR_ID)
                                .role(Role::Status)
                                .test_support()
                                .aria_label(text.clone())
                                .text_xs()
                                .text_color(paint.destructive)
                                .child(text),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .justify_end()
                            .when(!remote, |this| {
                                this.child(
                                    Button::new(BROWSE_REPO_ID)
                                        .label("Browse…")
                                        .outline()
                                        .small()
                                        .accessibility_label("Choose a folder")
                                        .disabled(adding || self.browsing.is_some())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.browse(window, cx)
                                        })),
                                )
                            })
                            .child(
                                Button::new(ADD_REPO_ID)
                                    .label(button_label)
                                    .primary()
                                    .small()
                                    .accessibility_label(button_name)
                                    .loading(adding)
                                    .disabled(adding)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_repo(window, cx)
                                    })),
                            ),
                    ),
            )
    }
}

struct Switches {
    busy: Option<RepoId>,
    error: Option<(RepoId, String)>,
}

/// A muted, one-line label under a repository's path.
fn detail_label(text: String, id: ElementId, paint: &Paint) -> impl IntoElement {
    Label::new(text)
        .id(id)
        .text_xs()
        .text_color(paint.muted_foreground)
        .truncate()
}

fn repo_row(
    row: RepoRowVm,
    choosing: Option<RepoId>,
    switches: &Switches,
    paint: &Paint,
    cx: &Context<RepositoriesSection>,
) -> impl IntoElement {
    let id = row.id;
    let switch_error = switches
        .error
        .as_ref()
        .filter(|(failed, _)| *failed == id)
        .map(|(_, text)| text.clone());
    v_flex()
        .id(repo_row_id(row.id))
        .role(Role::ListItem)
        .test_support()
        .aria_label(format!(
            "{}, {}, {}",
            row.name, row.path, row.source_control
        ))
        .w_full()
        .min_w_0()
        .child(
            Label::new(row.name)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(paint.foreground)
                .truncate(),
        )
        .child(
            Label::new(row.path)
                .text_xs()
                .text_color(paint.muted_foreground)
                .truncate(),
        )
        .child(detail_label(
            row.source_control,
            repo_source_control_id(id),
            paint,
        ))
        .when_some(row.host, |this, host| {
            this.child(detail_label(host, repo_host_id(id), paint))
        })
        .when(row.is_meta, |this| {
            this.child(
                div().child(
                    Tag::secondary().small().child(
                        Label::new(META_TAG)
                            .id(repo_meta_tag_id(id))
                            .text_color(cx.theme().secondary_foreground),
                    ),
                ),
            )
        })
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .when(row.can_set_meta, |this| {
                    this.child(
                        Button::new(repo_use_meta_id(id))
                            .label(USE_META_LABEL)
                            .outline()
                            .small()
                            .loading(choosing == Some(id))
                            .disabled(choosing.is_some())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose_meta_repo(id, window, cx)
                            })),
                    )
                })
                .child(
                    Button::new(repo_switch_id(id))
                        .label(if row.has_source_control {
                            TURN_OFF_LABEL
                        } else {
                            TURN_ON_LABEL
                        })
                        .outline()
                        .small()
                        .loading(switches.busy == Some(id))
                        .disabled(switches.busy.is_some())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.ask_to_switch(id, window, cx)
                        })),
                ),
        )
        .when_some(switch_error, |this, text| {
            this.child(
                div()
                    .id(repo_switch_error_id(id))
                    .role(Role::Status)
                    .test_support()
                    .aria_label(text.clone())
                    .text_xs()
                    .text_color(paint.destructive)
                    .child(text),
            )
        })
}

fn confirm_turn_off(
    section: WeakEntity<RepositoriesSection>,
    id: RepoId,
    window: &mut Window,
    cx: &mut App,
) {
    let cancel_focus = cx.focus_handle();
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_alert_dialog(window, cx, move |alert, window, cx| {
        if first_build.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let section = section.clone();
        alert
            .title(
                Label::new(TURN_OFF_TITLE)
                    .id(TURN_OFF_TITLE_ID)
                    .text_color(cx.theme().popover_foreground),
            )
            .description(
                Label::new(TURN_OFF_META_QUESTION)
                    .id(TURN_OFF_DESCRIPTION_ID)
                    .text_color(cx.theme().muted_foreground),
            )
            .on_ok(|_, _, _| true)
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new(TURN_OFF_CANCEL_ID)
                            .label("Cancel")
                            .outline()
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new(TURN_OFF_CONFIRM_ID)
                            .label(TURN_OFF_LABEL)
                            .danger()
                            .on_click(move |_, window, cx| {
                                let _ = section.update(cx, |section, cx| {
                                    section.switch_source_control(id, false, window, cx)
                                });
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}
