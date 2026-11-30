//! The Settings view in the right dock (drawn while the rail has it
//! selected; Intents shares the dock): a scrollable pane of collapsible
//! sections, each expanded until the user collapses it (remembered in
//! `app-state.json`):
//!
//! - **Appearance** (app scope, [`appearance`]): the theme ("System" or a
//!   theme) and the font as radio groups (Up/Down or Left/Right move to and
//!   select the adjacent option, wrapping), and the text size as a stepper
//!   over the token set's scale. A change applies live and is saved to
//!   `app-settings.json`.
//! - **Agent defaults** (Workspace scope, [`agent_defaults`]): "Agents
//!   working at once", a menu of "No limit" and 1 to 16. The daemon's
//!   answer, not the press, changes the value shown.
//! - **Secrets** (Workspace scope, [`secrets`]): where each of the daemon's
//!   secrets points and whether it resolves, never a value: the agent's
//!   environment, the providers, each plugin's declared secrets and the
//!   entries nothing uses, from the model's overview, and "Check now". The
//!   overview is read again when the section comes into view. One inline
//!   form at a time changes a pointer ("Change", "Add variable"), and a
//!   row's "Remove" takes an entry of `secrets.toml` out; one secrets
//!   command runs at a time.
//! - **Source repositories** (Workspace scope, [`repositories`]): the
//!   daemon's repositories, each with its source control and the button that
//!   turns it on or off, and an "Add repository" form: which of the three a
//!   folder is (a plain folder, an existing or a new git repository), and a
//!   field for its local path.
//! - **Limits** (Workspace scope, [`limits`]): the limits that hold the
//!   queue ("Hold the queue while"): CPU use, free memory, free disk space,
//!   the tokens of today and of this week, each a menu of "Off" and the
//!   values offered, and the plan's limit, "Off" or "On"; their two help
//!   lines; and, while connected, the `Now` block of what the daemon
//!   measures. The limits are part of the Agent defaults record, which the
//!   daemon replaces whole, so one change of the record is in flight at a
//!   time across both sections, and the daemon's answer, not the press,
//!   changes the value shown.
//!
//! Each section is a labeled group; its header is a button that exposes
//! whether it is expanded. The New agent button, when there is no repository,
//! asks for Source repositories ([`ShellEvent::FocusSettings`]): the section
//! is expanded and scrolled toward the top of the pane, as far as the content
//! below it allows (with Limits collapsed below it, that may leave it at the
//! bottom of the pane, still in view), and its path field takes the focus.
//! Secrets is asked for too, by the "Open Settings, Secrets" button
//! ([`open_secrets_button`]) beside a refusal for the agent's environment and
//! under a tool whose plugin waits for a secret: it is expanded and scrolled
//! to in the same way, and its header takes the focus, so the next Tab stays
//! in the section (Check now). No other section is ever asked for.
//!
//! The pane paints its whole area from `Region::RightPane` (`card`,
//! `card-foreground`); muted text, errors and borders come from tokens.

mod agent_defaults;
mod appearance;
mod limits;
mod repositories;
mod secrets;

use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{v_flex, ActiveTheme as _, Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Role, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, TestSupportExt as _, Window,
};
use smithagents_core::agent::AddSourceControl;
use smithagents_core::ids::RepoId;

use crate::model::Connection;
use crate::secrets_vm::OPEN_SECRETS_LABEL;
use crate::shell::SETTINGS_PANEL;
use crate::shell_state::{RightView, ShellEvent, ShellState};
use crate::theme_adapter::{region_paint, token_paint, Region};
use crate::view_models::{SettingsSection, ADD_CHOICES};
use crate::views::pane_heading;
use crate::views::rail::RailEntry;

use agent_defaults::DefaultsControl;
pub use agent_defaults::{
    queue_limit_item_id, QUEUE_LIMIT_ERROR_ID, QUEUE_LIMIT_HELP, QUEUE_LIMIT_HELP_ID,
    QUEUE_LIMIT_ID, QUEUE_LIMIT_LABEL, QUEUE_LIMIT_LABEL_ID,
};
pub use appearance::{
    init, SelectNextOption, SelectPreviousOption, FONT_LABEL, FONT_OPTIONS_ID, RADIO_KEY_CONTEXT,
    TEXT_SIZE_DOWN_ID, TEXT_SIZE_ID, TEXT_SIZE_LABEL, TEXT_SIZE_UP_ID, TEXT_SIZE_VALUE_ID,
    THEME_LABEL, THEME_OPTIONS_ID,
};
pub use limits::{
    limit_error_id, limit_item_id, BUDGETS_HELP_ID, LIMITS_CAPTION_ID, LIMITS_HELP_ID,
    LIMITS_NOW_ID,
};
pub use repositories::{
    repo_meta_tag_id, repo_row_id, repo_source_control_id, repo_switch_error_id, repo_switch_id,
    repo_use_meta_id, ADD_CHOICES_ID, ADD_CHOICES_LABEL, ADD_REPO_ID, BROWSE_REPO_ID, META_TAG,
    REPOS_EMPTY_ID, REPO_LIST_ID, REPO_META_ERROR_ID, REPO_PATH_ERROR_ID, REPO_PATH_INPUT_ID,
    REPO_PATH_LABEL, REPO_PATH_LABEL_ID, TURN_OFF_CANCEL_ID, TURN_OFF_CONFIRM_ID,
    TURN_OFF_DESCRIPTION_ID, TURN_OFF_TITLE_ID,
};
pub use secrets::{
    plugin_group_id, provider_line_id, secret_change_id, secret_message_id, secret_origin_id,
    secret_remove_id, secret_row_error_id, secret_row_id, secret_state_id, secret_state_mark_id,
    secret_warning_id, secret_warning_mark_id, sign_in_line_id, ADD_VARIABLE_ID,
    AGENT_ENV_EMPTY_ID, AGENT_ENV_GROUP_ID, AGENT_ENV_HELP_ID, AGENT_ENV_INHERITED_ID,
    AGENT_ENV_NO_WALL_ID, NO_PLUGIN_SECRETS_ID, POINTS_TO_ID, PROVIDERS_GROUP_ID,
    SECRETS_CHECK_ERROR_ID, SECRETS_CHECK_ID, SECRETS_FILE_ID, SECRETS_FILE_NOTE_ID,
    SECRETS_INTRO_ID, SECRETS_UNKNOWN_ID, SECRET_CANCEL_ID, SECRET_FIELD_INPUT_ID,
    SECRET_FIELD_NOTE_ID, SECRET_FIELD_PROBLEM_ID, SECRET_FORM_ERROR_ID, SECRET_FORM_ID,
    SECRET_FORM_NOTE_ID, SECRET_NAME_INPUT_ID, SECRET_NAME_PROBLEM_ID, SECRET_REMOTE_NOTE_ID,
    SECRET_REMOVE_CANCEL_ID, SECRET_REMOVE_CONFIRM_ID, SECRET_REMOVE_TEXT_ID,
    SECRET_REMOVE_TITLE_ID, SECRET_SAVE_ID, UNUSED_LINE_ID,
};

/// Element id of the pane's heading.
pub const SETTINGS_TITLE_ID: &str = "settings-title";
/// Element id of the scrolling container that holds the sections.
pub const SETTINGS_SCROLL_ID: &str = "settings-scroll";

/// Element id of a section (a labeled group).
pub fn section_id(section: SettingsSection) -> ElementId {
    ElementId::Name(format!("settings-section-{}", section.as_str()).into())
}

/// Element id of a section's header button (expands and collapses it).
pub fn section_header_id(section: SettingsSection) -> ElementId {
    ElementId::Name(format!("settings-header-{}", section.as_str()).into())
}

pub struct SettingsPane {
    state: Entity<ShellState>,
    focus: FocusHandle,
    /// The sections' scroll position (each section is one child).
    scroll: ScrollHandle,
    /// The "Add repository" path field.
    path_input: Entity<InputState>,
    /// The source control the next add asks for (the form's three-way
    /// choice).
    add_choice: AddSourceControl,
    /// The line under the path field: why the last add was refused or
    /// failed. Cleared when the text changes.
    path_error: Option<String>,
    /// The add in flight, if any; the field and its buttons are disabled
    /// while it runs. Dropping it gives the add up.
    adding: Option<Task<()>>,
    /// What the add in flight was sent for.
    sent: Option<SentAdd>,
    /// An add given up on (timeout, connection drop) that the daemon may
    /// still finish: when its repository appears, the stale "did not
    /// answer" line and the field are cleared.
    given_up: Option<SentAdd>,
    /// The folder picker, while it is open.
    browsing: Option<Task<()>>,
    /// The change of the agent defaults in flight, if any (one for the
    /// whole section), and the control it was sent from. Dropping it gives
    /// it up.
    defaults_command: Option<(DefaultsControl, Task<()>)>,
    /// Why the last change of the agent defaults failed, and the control it
    /// was sent from, under which the line shows.
    defaults_error: Option<(DefaultsControl, String)>,
    /// The meta repository choice in flight, if any, and the repository it
    /// was sent for. Dropping it gives it up.
    meta_command: Option<(RepoId, Task<()>)>,
    /// The line under the repository list: why the last choice failed.
    meta_error: Option<String>,
    /// The source control switch in flight, if any, and the repository it
    /// was sent for. Dropping it gives it up.
    switching: Option<(RepoId, Task<()>)>,
    /// The line in a repository's row: why its last switch failed.
    switch_error: Option<(RepoId, String)>,
    /// The one secrets command in flight, if any, and what it is. Dropping
    /// it gives it up.
    secrets_busy: Option<(secrets::SecretsBusy, Task<()>)>,
    /// The line under Check now: why the last check failed, or that the
    /// daemon goes on checking.
    secrets_check_error: Option<String>,
    /// The line in a row of the Secrets section: why its last command
    /// failed.
    secret_row_error: Option<(crate::secrets_vm::RowTarget, String)>,
    /// The Secrets section's one form, while it is open: what it is for,
    /// its inputs and their subscriptions, its choice and its error line.
    /// Dropping it drops what was typed.
    secret_form: Option<secrets::SecretForm>,
    /// The Secrets control the focus goes back to (a row's Change, or Add
    /// variable) when the form closes or after a Remove; it tracks
    /// `secret_return_focus`.
    secret_return: Option<secrets::FormFor>,
    secret_return_focus: FocusHandle,
    /// The read of the secrets overview asked for as the section came into
    /// view; it blocks nothing.
    secrets_refresh: Option<Task<()>>,
    /// Whether the Secrets section is in view (the right dock open on
    /// Settings, the section expanded), to notice it coming into view.
    secrets_in_view: bool,
    /// The connection as last seen, to notice it dropping.
    connection: Connection,
    /// One focus handle per theme option, and per font option (their radio
    /// groups move the focus with the arrow keys).
    theme_focus: Vec<FocusHandle>,
    font_focus: Vec<FocusHandle>,
    /// One focus handle per choice of the add form.
    add_choice_focus: Vec<FocusHandle>,
    /// One focus handle per choice of the Secrets form's "Points to".
    points_to_focus: Vec<FocusHandle>,
    /// The Secrets section's header, which takes the focus when the section
    /// is asked for.
    secrets_header_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// An add as it was sent.
struct SentAdd {
    path: PathBuf,
    /// The path resolved on disk, filled in when the add is given up (the
    /// daemon records the git top level of the real path).
    canonical: Option<PathBuf>,
    /// The repositories the model had when it was sent: a repository that
    /// appears later and matches the path is this add's.
    known: HashSet<RepoId>,
}

impl SettingsPane {
    pub fn new(state: Entity<ShellState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(repositories::PATH_PLACEHOLDER));
        let subscriptions = vec![
            cx.observe_in(&state, window, |this, _, window, cx| {
                this.on_state_changed(window, cx)
            }),
            cx.subscribe_in(&state, window, |this, _, event: &ShellEvent, window, cx| {
                if let ShellEvent::FocusSettings(section) = event {
                    this.focus_section(*section, window, cx);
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
        ];
        Self {
            connection: state.read(cx).model().connection(),
            secrets_in_view: secrets::secrets_in_view(state.read(cx)),
            state,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            path_input,
            add_choice: ADD_CHOICES[0].0,
            path_error: None,
            adding: None,
            sent: None,
            given_up: None,
            browsing: None,
            defaults_command: None,
            defaults_error: None,
            meta_command: None,
            meta_error: None,
            switching: None,
            switch_error: None,
            secrets_busy: None,
            secrets_check_error: None,
            secret_row_error: None,
            secret_form: None,
            secret_return: None,
            secret_return_focus: cx.focus_handle(),
            secrets_refresh: None,
            theme_focus: Vec::new(),
            font_focus: Vec::new(),
            add_choice_focus: Vec::new(),
            points_to_focus: Vec::new(),
            secrets_header_focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    fn on_state_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connection = self.state.read(cx).model().connection();
        let dropped =
            self.connection == Connection::Connected && connection != Connection::Connected;
        self.connection = connection;
        // The answer may never come; the repository, if the daemon added it,
        // arrives with the next snapshot.
        if dropped && self.adding.is_some() {
            tracing::warn!("the connection dropped while an add waited");
            self.give_up_add(cx);
        }
        if dropped && self.defaults_command.is_some() {
            self.give_up_defaults();
        }
        if dropped && self.meta_command.is_some() {
            self.give_up_meta_repo();
        }
        if dropped && self.switching.is_some() {
            self.give_up_switch();
        }
        if dropped {
            self.give_up_secrets();
        }
        self.notice_late_add(window, cx);
        self.notice_secrets_in_view(window, cx);
        self.notice_secret_form_gone(window, cx);
        self.notice_remove_button_gone(window, cx);
        cx.notify();
    }

    /// Scrolls toward `section` (expanded by the request), as far as the
    /// content below it allows, and, for Source repositories, focuses the
    /// path field. For Secrets it focuses the section's header, so the next
    /// Tab stays in the section rather than going to Appearance, far above.
    fn focus_section(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(?section, "focusing a settings section");
        self.scroll.scroll_to_top_of_item(section.index());
        if section == SettingsSection::Repositories {
            self.path_input
                .update(cx, |input, cx| input.focus(window, cx));
        }
        if section == SettingsSection::Secrets {
            self.secrets_header_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn toggle_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            let expanded = state.settings_section_expanded(section);
            state.set_settings_section_expanded(section, !expanded, cx)
        });
    }

    /// One collapsible section: a header button, then `content` while
    /// expanded.
    fn section(
        &self,
        section: SettingsSection,
        content: AnyElement,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let expanded = self.state.read(cx).settings_section_expanded(section);
        let title = section.title();
        v_flex()
            .id(section_id(section))
            .role(Role::Group)
            .test_support()
            .aria_label(title)
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(paint.border)
            .child(
                Button::new(section_header_id(section))
                    .ghost()
                    .small()
                    .w_full()
                    .justify_start()
                    .icon(
                        Icon::new(if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .text_color(paint.muted_foreground),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(paint.foreground)
                            .child(title),
                    )
                    .accessibility_label(title)
                    .aria_expanded(expanded)
                    .when(section == SettingsSection::Secrets, |header| {
                        header.track_focus(&self.secrets_header_focus)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(section, cx))),
            )
            .when(expanded, |this| {
                this.child(div().w_full().px_3().pt_1().pb_3().child(content))
            })
    }
}

impl BasePanel for SettingsPane {
    fn panel_name(&self) -> &'static str {
        SETTINGS_PANEL
    }

    /// Drawn only while the rail has Settings selected, so the dock's group
    /// has one visible panel and draws no tab bar.
    fn visible(&self, cx: &App) -> bool {
        self.state.read(cx).right_view() == RightView::Entry(RailEntry::Settings)
    }

    /// The dock is locked to the shell's layout; its panels never close.
    fn closable(&self, _: &App) -> bool {
        false
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for SettingsPane {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some("Settings".into())
    }

    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        "Settings"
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

impl EventEmitter<PanelEvent> for SettingsPane {}

impl Focusable for SettingsPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_radio_focus(cx);
        self.sync_secret_placeholder(window, cx);
        let paint = Paint::new(self.state.read(cx), cx);
        // One child per section, in `SettingsSection::ALL` order, which is
        // what `SettingsSection::index` (the scroll target) counts.
        let sections: Vec<_> = SettingsSection::ALL
            .into_iter()
            .map(|section| {
                let content = match section {
                    SettingsSection::Appearance => {
                        self.appearance_content(&paint, cx).into_any_element()
                    }
                    SettingsSection::AgentDefaults => {
                        self.agent_defaults_content(&paint, cx).into_any_element()
                    }
                    SettingsSection::Secrets => self.secrets_content(&paint, cx).into_any_element(),
                    SettingsSection::Repositories => {
                        self.repositories_content(&paint, cx).into_any_element()
                    }
                    SettingsSection::Limits => self.limits_content(&paint, cx).into_any_element(),
                };
                self.section(section, content, &paint, cx)
            })
            .collect();
        v_flex()
            .id(SETTINGS_PANEL)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .bg(paint.surface)
            .text_color(paint.foreground)
            .child(
                pane_heading(SETTINGS_TITLE_ID, "Settings", paint.foreground)
                    .flex_none()
                    .px_3()
                    .pt_3()
                    .pb_2(),
            )
            .child(
                v_flex()
                    .id(SETTINGS_SCROLL_ID)
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(sections),
            )
    }
}

/// The colors one frame of the pane paints with, all from the theme.
struct Paint {
    surface: Hsla,
    foreground: Hsla,
    muted_foreground: Hsla,
    /// Inline errors.
    destructive: Hsla,
    border: Hsla,
    /// A checked radio's ring and fill, and its dot.
    primary: Hsla,
    primary_foreground: Hsla,
    /// An unchecked radio's ring.
    input: Hsla,
    /// The keyboard focus ring.
    ring: Hsla,
    radius: gpui_kit::Pixels,
}

impl Paint {
    fn new(state: &ShellState, cx: &App) -> Self {
        let native = state.native_theme();
        let (surface, foreground) = region_paint(native, Region::RightPane, cx);
        Self {
            surface,
            foreground,
            muted_foreground: token_paint(native, "muted-foreground", cx),
            destructive: token_paint(native, "destructive", cx),
            border: token_paint(native, "border", cx),
            primary: token_paint(native, "primary", cx),
            primary_foreground: token_paint(native, "primary-foreground", cx),
            input: token_paint(native, "input", cx),
            ring: token_paint(native, "ring", cx),
            radius: cx.theme().radius,
        }
    }
}

/// "Open Settings, Secrets", a small outline button named by its label, at
/// element id `id`: beside a refusal for the agent's environment, and under
/// a tool whose plugin waits for a secret. It routes and does nothing else:
/// Settings shows with the Secrets section expanded, scrolled to and its
/// header focused ([`ShellState::request_settings_focus`]); the section reads the overview
/// as it comes into view, as it always does. Its log line names `id` alone.
pub(crate) fn open_secrets_button(id: &'static str, state: &Entity<ShellState>) -> Button {
    let state = state.downgrade();
    Button::new(id)
        .label(OPEN_SECRETS_LABEL)
        .outline()
        .small()
        .on_click(move |_, _, cx| {
            tracing::debug!(from = %id, "opening Settings, Secrets");
            let _ = state.update(cx, |state, cx| {
                state.request_settings_focus(SettingsSection::Secrets, cx)
            });
        })
}

/// A field's visible caption (its accessible name is on the control).
fn caption(text: &'static str, paint: &Paint) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(paint.muted_foreground)
        .child(text)
}
