//! The Secrets section, between Agent defaults and Source repositories:
//! where each of the open Workspace's daemon's secrets points and whether it
//! resolves, never a value.
//!
//! Everything shown comes from the model's overview (`ShellModel::secrets`)
//! as [`secrets_vm`] reads it, each text of the daemon already cleaned and
//! cut; the section keeps no overview of its own. Top to bottom: the first
//! line; "Check now" and the line under it; while `secrets.toml` cannot be
//! used, the file's line and what that stops; the agent's environment (its
//! help lines, a row per variable or why there is none, the sign-in line of
//! each agent program a variable assigns, "Add variable"); the providers; a
//! group per plugin that declares a secret, under its name; the entries
//! nothing uses. Without an overview only the first line, Check now and the
//! line that says why there is none ("not said yet", or not connected).
//!
//! A row: its title (and a plugin secret's key, muted), its origin, its
//! state as a 6 px mark in its tone's token and the state's word (never the
//! colour alone), the state's sentence, the daemon's warning after a
//! `status-warn` mark, in the daemon's words and never as an error, and its
//! buttons, each named for what it does and to which row. By the keyboard a
//! row is its "Change", then its "Remove" when it has one.
//!
//! One secrets command runs at a time. Check now sends `check_secrets`
//! through the shell's command timeout; while it runs it reads "Checking…"
//! and every control of the section is disabled; the rows change when the
//! overview reaches the model (the link sends it). No answer in time: the
//! daemon goes on checking ([`CHECK_GOES_ON_TEXT`]); a refusal: its
//! sentence; a dropped connection gives the check up ("The daemon did not
//! answer"). The answer of a check given up is never applied. Nothing of the
//! section goes through the status bar, which logs its text: the app's log
//! never holds a name, a reference or a sentence of the daemon, and a
//! failure is logged by [`LinkError::logged`] alone.
//!
//! When the section comes into view (its header expands it, or the right
//! dock turns to Settings while it is expanded) while connected, it reads
//! the overview again; that read blocks nothing and its failure shows
//! nowhere. The connect reads it, so the pane's creation and a reconnect do
//! not.
//!
//! The form that changes a pointer (Change, Add variable, Remove) is not
//! wired yet: its buttons are drawn, disabled while a command runs or while
//! the file cannot be used.

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, Context, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};
use smithagents_core::secrets::SecretsOverview;

use super::{caption, Paint, SettingsPane};
use crate::link::LinkError;
use crate::model::Connection;
use crate::secrets_vm::{
    secret_error_text, secrets_vm, PluginGroupVm, RowTarget, SecretRowVm, SecretsVm, StateTone,
    ADD_VARIABLE_LABEL, AGENT_ENV_CAPTION, AGENT_ENV_HELP, CHANGE_LABEL, CHECKING_LABEL,
    CHECK_GOES_ON_TEXT, CHECK_NOW_LABEL, FILE_STOPS_AGENTS, INHERITED_NOT_MASKED,
    NOT_SAID_YET_TEXT, NO_PLUGIN_SECRETS_TEXT, NO_WALL, PROVIDERS_CAPTION, REMOVE_LABEL,
    SECRETS_INTRO,
};
use crate::shell_state::{RightView, ShellState};
use crate::theme_adapter::token_paint;
use crate::view_models::{SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::answered;
use crate::views::rail::RailEntry;

/// Element id of the section's first line.
pub const SECRETS_INTRO_ID: &str = "secrets-intro";
/// Element id of the "Check now" button.
pub const SECRETS_CHECK_ID: &str = "secrets-check";
/// Element id of the line under Check now (a status): why the last check
/// failed, or that the daemon goes on checking.
pub const SECRETS_CHECK_ERROR_ID: &str = "secrets-check-error";
/// Element id of the file's line, while `secrets.toml` cannot be used.
pub const SECRETS_FILE_ID: &str = "secrets-file";
/// Element id of the line under the file's line: what a file that cannot
/// be used stops.
pub const SECRETS_FILE_NOTE_ID: &str = "secrets-file-note";
/// Element id of the line shown without an overview: the daemon has not
/// said yet, or the app is not connected.
pub const SECRETS_UNKNOWN_ID: &str = "secrets-unknown";
/// Element id of the agent's environment, a group named "Agent
/// environment".
pub const AGENT_ENV_GROUP_ID: &str = "secrets-agent-env";
/// Element id of the agent environment's help line.
pub const AGENT_ENV_HELP_ID: &str = "secrets-agent-env-help";
/// Element id of the line that says an inherited value is not masked.
pub const AGENT_ENV_INHERITED_ID: &str = "secrets-agent-env-inherited";
/// Element id of the line that says Workspaces on one computer are no wall.
pub const AGENT_ENV_NO_WALL_ID: &str = "secrets-agent-env-no-wall";
/// Element id of the line in place of the variables when there is none.
pub const AGENT_ENV_EMPTY_ID: &str = "secrets-agent-env-empty";
/// Element id of the "Add variable" button.
pub const ADD_VARIABLE_ID: &str = "secrets-add-variable";
/// Element id of the providers' lines, a group named "Providers".
pub const PROVIDERS_GROUP_ID: &str = "secrets-providers";
/// Element id of the line in place of the plugins' groups when no plugin
/// declares a secret.
pub const NO_PLUGIN_SECRETS_ID: &str = "secrets-no-plugin-secrets";
/// Element id of the line of the entries nothing uses.
pub const UNUSED_LINE_ID: &str = "secrets-unused";

/// The size of a state's mark, and of the warning's.
const MARK_SIZE: f32 = 6.;

/// Element id of the agent environment's `ix`th sign-in line.
pub fn sign_in_line_id(ix: usize) -> ElementId {
    ElementId::Name(format!("secrets-sign-in-{ix}").into())
}

/// Element id of the `ix`th provider's line.
pub fn provider_line_id(ix: usize) -> ElementId {
    ElementId::Name(format!("secrets-provider-{ix}").into())
}

/// Element id of a plugin's group, named by the plugin's name.
pub fn plugin_group_id(plugin_id: &str) -> ElementId {
    ElementId::Name(format!("secrets-plugin-{plugin_id}").into())
}

/// What a row's ids start with: `secrets-var-<name>`, or
/// `secrets-plugin-<plugin id>/<key>`. No variable's name, plugin id or key
/// holds a `/`, so no two rows' ids, nor a row's and one of its parts', are
/// alike. An id is never shown, so it names the target as it came.
fn row_stem(target: &RowTarget) -> String {
    match target {
        RowTarget::Variable { name } => format!("secrets-var-{name}"),
        RowTarget::Plugin { plugin_id, key } => format!("secrets-plugin-{plugin_id}/{key}"),
    }
}

/// Element id of a part of a row: its stem, `/`, the part.
fn row_part(target: &RowTarget, part: &str) -> ElementId {
    ElementId::Name(format!("{}/{part}", row_stem(target)).into())
}

/// Element id of a row, a group named by its title (and key).
pub fn secret_row_id(target: &RowTarget) -> ElementId {
    ElementId::Name(row_stem(target).into())
}

/// Element id of a row's origin.
pub fn secret_origin_id(target: &RowTarget) -> ElementId {
    row_part(target, "origin")
}

/// Element id of a row's state, its word.
pub fn secret_state_id(target: &RowTarget) -> ElementId {
    row_part(target, "state")
}

/// Element id of a row's state's mark, before its word.
pub fn secret_state_mark_id(target: &RowTarget) -> ElementId {
    row_part(target, "state-mark")
}

/// Element id of a row's state's sentence.
pub fn secret_message_id(target: &RowTarget) -> ElementId {
    row_part(target, "message")
}

/// Element id of the daemon's warning in a row.
pub fn secret_warning_id(target: &RowTarget) -> ElementId {
    row_part(target, "warning")
}

/// Element id of the warning's mark, before its text.
pub fn secret_warning_mark_id(target: &RowTarget) -> ElementId {
    row_part(target, "warning-mark")
}

/// Element id of a row's "Change" button.
pub fn secret_change_id(target: &RowTarget) -> ElementId {
    row_part(target, "change")
}

/// Element id of a row's "Remove" button.
pub fn secret_remove_id(target: &RowTarget) -> ElementId {
    row_part(target, "remove")
}

/// Element id of the line in a row that says why its last command failed
/// (a status).
pub fn secret_row_error_id(target: &RowTarget) -> ElementId {
    row_part(target, "error")
}

/// The secrets command in flight, one at a time for the whole section.
/// Never logged: a command that names a row holds a variable's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SecretsBusy {
    /// Check now.
    Check,
}

/// Whether the Secrets section is in view: the right dock shows Settings
/// and the section is expanded.
pub(super) fn secrets_in_view(state: &ShellState) -> bool {
    state.right_view() == RightView::Entry(RailEntry::Settings)
        && state.settings_section_expanded(SettingsSection::Secrets)
}

impl SettingsPane {
    /// Notes whether the section is in view, and reads the overview again
    /// when it comes into view while connected.
    pub(super) fn notice_secrets_in_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_view = secrets_in_view(self.state.read(cx));
        let came_into_view = in_view && !self.secrets_in_view;
        self.secrets_in_view = in_view;
        if came_into_view && self.connection == Connection::Connected {
            self.refresh_secrets(window, cx);
        }
    }

    /// Reads the overview again; it reaches the model through the link. A
    /// newer read replaces one still running. Its failure is logged at debug
    /// and shown nowhere.
    fn refresh_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (command, timeout) = {
            let state = self.state.read(cx);
            (
                state
                    .secret_commands()
                    .map(|commands| commands.refresh_secrets()),
                state.command_timeout(),
            )
        };
        let Some(command) = command else {
            tracing::debug!("no link to read the secrets through");
            return;
        };
        tracing::debug!("reading the secrets again");
        let timer = cx.background_executor().timer(timeout);
        self.secrets_refresh = Some(cx.spawn_in(window, async move |this, cx| {
            match answered(command, timer).await {
                None => tracing::debug!("the daemon did not answer a read of the secrets in time"),
                Some(Ok(_)) => tracing::debug!("the secrets read again"),
                Some(Err(e)) => {
                    tracing::debug!(error = %e.logged(), "cannot read the secrets again");
                }
            }
            let _ = this.update(cx, |this, _| this.secrets_refresh = None);
        }));
    }

    /// Check now: asks the daemon to check every secret. Does nothing while
    /// a secrets command is in flight, or while not connected.
    fn check_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.secrets_busy.is_some() {
            tracing::debug!("a secrets command is already in flight");
            return;
        }
        let (command, timeout) = {
            let state = self.state.read(cx);
            if state.model().connection() != Connection::Connected {
                return;
            }
            (
                state
                    .secret_commands()
                    .map(|commands| commands.check_secrets()),
                state.command_timeout(),
            )
        };
        let Some(command) = command else {
            self.secrets_check_error = Some(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        tracing::debug!("checking the secrets");
        self.secrets_check_error = None;
        let timer = cx.background_executor().timer(timeout);
        let task = cx.spawn_in(window, async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| this.finish_check(answer, cx));
        });
        self.secrets_busy = Some((SecretsBusy::Check, task));
        cx.notify();
    }

    /// `answer` is `None` when the daemon did not answer in time: it goes
    /// on, and each state it finds reaches the rows as it is found. On
    /// success the overview reaches the model through the link.
    fn finish_check(
        &mut self,
        answer: Option<Result<SecretsOverview, LinkError>>,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.secrets_busy, Some((SecretsBusy::Check, _))) {
            return;
        }
        self.secrets_busy = None;
        match answer {
            None => {
                tracing::debug!(
                    "the daemon is still checking the secrets after the command timeout"
                );
                self.secrets_check_error = Some(CHECK_GOES_ON_TEXT.to_owned());
            }
            Some(Ok(_)) => tracing::debug!("the secrets are checked"),
            Some(Err(e)) => {
                tracing::warn!(error = %e.logged(), "cannot check the secrets");
                self.secrets_check_error = Some(secret_error_text(&e));
            }
        }
        cx.notify();
    }

    /// Stops waiting for the secrets command in flight (the connection
    /// dropped): its answer, if one comes, is never applied.
    pub(super) fn give_up_secrets(&mut self) {
        let Some((busy, _)) = self.secrets_busy.take() else {
            return;
        };
        tracing::warn!("the connection dropped while a secrets command waited");
        match busy {
            SecretsBusy::Check => {
                self.secrets_check_error = Some(DAEMON_SILENT_TEXT.to_owned());
            }
        }
    }

    pub(super) fn secrets_content(&self, paint: &Paint, cx: &Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let model = state.model();
        let connected = model.connection() == Connection::Connected;
        let vm = model.secrets().map(secrets_vm);
        let busy = self.secrets_busy.as_ref().map(|(busy, _)| busy.clone());
        let tones = Tones::new(state, cx);
        let body = match vm {
            Some(vm) => self
                .secrets_body(vm, busy.is_some(), paint, &tones)
                .into_any_element(),
            None => line(
                SECRETS_UNKNOWN_ID,
                if connected {
                    NOT_SAID_YET_TEXT
                } else {
                    NOT_CONNECTED_TEXT
                },
                paint.muted_foreground,
            )
            .into_any_element(),
        };
        v_flex()
            .w_full()
            .gap_3()
            .child(line(
                SECRETS_INTRO_ID,
                SECRETS_INTRO,
                paint.muted_foreground,
            ))
            .child(self.check_now(busy.as_ref(), connected, paint, cx))
            .child(body)
    }

    /// Check now, and the line under it.
    fn check_now(
        &self,
        busy: Option<&SecretsBusy>,
        connected: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let checking = busy == Some(&SecretsBusy::Check);
        v_flex()
            .w_full()
            .gap_1()
            .child(
                div().child(
                    Button::new(SECRETS_CHECK_ID)
                        .label(if checking {
                            CHECKING_LABEL
                        } else {
                            CHECK_NOW_LABEL
                        })
                        .outline()
                        .small()
                        .loading(checking)
                        .disabled(busy.is_some() || !connected)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.check_secrets(window, cx)),
                        ),
                ),
            )
            .when_some(self.secrets_check_error.clone(), |this, text| {
                // The daemon going on is no failure.
                let color = if text == CHECK_GOES_ON_TEXT {
                    paint.muted_foreground
                } else {
                    paint.destructive
                };
                this.child(status_line(SECRETS_CHECK_ERROR_ID.into(), text, color))
            })
    }

    /// Everything the overview says, under Check now.
    fn secrets_body(
        &self,
        vm: SecretsVm,
        busy: bool,
        paint: &Paint,
        tones: &Tones,
    ) -> impl IntoElement {
        // The daemon refuses every edit while the file cannot be used.
        let edits_disabled = busy || vm.file_unusable;
        let rows = Rows {
            edits_disabled,
            error: self.secret_row_error.as_ref(),
        };
        let no_plugin = vm.plugins.is_empty();
        v_flex()
            .w_full()
            .gap_4()
            .when_some(vm.file_line, |this, file_line| {
                this.child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(line(SECRETS_FILE_ID, file_line, paint.destructive))
                        .child(line(
                            SECRETS_FILE_NOTE_ID,
                            FILE_STOPS_AGENTS,
                            paint.muted_foreground,
                        )),
                )
            })
            .child(
                v_flex()
                    .id(AGENT_ENV_GROUP_ID)
                    .role(Role::Group)
                    .test_support()
                    .aria_label(AGENT_ENV_CAPTION)
                    .w_full()
                    .gap_2()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_0p5()
                            .child(caption(AGENT_ENV_CAPTION, paint))
                            .child(line(
                                AGENT_ENV_HELP_ID,
                                AGENT_ENV_HELP,
                                paint.muted_foreground,
                            ))
                            .child(line(
                                AGENT_ENV_INHERITED_ID,
                                INHERITED_NOT_MASKED,
                                paint.muted_foreground,
                            ))
                            .child(line(AGENT_ENV_NO_WALL_ID, NO_WALL, paint.muted_foreground)),
                    )
                    .children(
                        vm.variables
                            .into_iter()
                            .map(|row| rows.row(row, paint, tones)),
                    )
                    .when_some(vm.variables_empty_text, |this, text| {
                        this.child(line(AGENT_ENV_EMPTY_ID, text, paint.muted_foreground))
                    })
                    .children(
                        vm.sign_in_lines.into_iter().enumerate().map(|(ix, text)| {
                            line(sign_in_line_id(ix), text, paint.muted_foreground)
                        }),
                    )
                    .child(
                        div().child(
                            Button::new(ADD_VARIABLE_ID)
                                .label(ADD_VARIABLE_LABEL)
                                .outline()
                                .small()
                                .disabled(edits_disabled),
                        ),
                    ),
            )
            .when(!vm.providers.is_empty(), |this| {
                this.child(
                    v_flex()
                        .id(PROVIDERS_GROUP_ID)
                        .role(Role::Group)
                        .test_support()
                        .aria_label(PROVIDERS_CAPTION)
                        .w_full()
                        .gap_0p5()
                        .child(caption(PROVIDERS_CAPTION, paint))
                        .children(
                            vm.providers.into_iter().enumerate().map(|(ix, text)| {
                                line(provider_line_id(ix), text, paint.foreground)
                            }),
                        ),
                )
            })
            .children(
                vm.plugins
                    .into_iter()
                    .map(|group| rows.plugin_group(group, paint, tones)),
            )
            .when(no_plugin, |this| {
                this.child(line(
                    NO_PLUGIN_SECRETS_ID,
                    NO_PLUGIN_SECRETS_TEXT,
                    paint.muted_foreground,
                ))
            })
            .when_some(vm.unused_line, |this, text| {
                this.child(line(UNUSED_LINE_ID, text, paint.muted_foreground))
            })
    }
}

/// The colours of the states' marks and of the daemon's warning, from the
/// theme's tokens.
struct Tones {
    neutral: Hsla,
    ok: Hsla,
    warn: Hsla,
    error: Hsla,
}

impl Tones {
    fn new(state: &ShellState, cx: &App) -> Self {
        let native = state.native_theme();
        let paint = |tone: StateTone| token_paint(native, tone.token(), cx);
        Self {
            neutral: paint(StateTone::Neutral),
            ok: paint(StateTone::Ok),
            warn: paint(StateTone::Warn),
            error: paint(StateTone::Error),
        }
    }

    fn of(&self, tone: StateTone) -> Hsla {
        match tone {
            StateTone::Neutral => self.neutral,
            StateTone::Ok => self.ok,
            StateTone::Warn => self.warn,
            StateTone::Error => self.error,
        }
    }
}

/// How this frame draws the rows: whether their edits wait, and the row
/// whose last command failed, with its sentence.
struct Rows<'a> {
    edits_disabled: bool,
    error: Option<&'a (RowTarget, String)>,
}

impl Rows<'_> {
    /// A plugin's secrets, in a group named by the plugin's name.
    fn plugin_group(&self, group: PluginGroupVm, paint: &Paint, tones: &Tones) -> impl IntoElement {
        v_flex()
            .id(plugin_group_id(&group.plugin_id))
            .role(Role::Group)
            .test_support()
            .aria_label(group.name.clone())
            .w_full()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(paint.muted_foreground)
                    .child(group.name),
            )
            .children(
                group
                    .rows
                    .into_iter()
                    .map(|row| self.row(row, paint, tones)),
            )
    }

    /// One row, a group named by its title (and a plugin secret's key).
    fn row(&self, row: SecretRowVm, paint: &Paint, tones: &Tones) -> impl IntoElement {
        let target = &row.target;
        let error = self
            .error
            .filter(|(failed, _)| failed == target)
            .map(|(_, text)| text.clone());
        let name = match &row.key {
            Some(key) => format!("{}, {key}", row.title),
            None => row.title.clone(),
        };
        v_flex()
            .id(secret_row_id(target))
            .role(Role::Group)
            .test_support()
            .aria_label(name)
            .w_full()
            .min_w_0()
            .gap_0p5()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_baseline()
                    .child(
                        Label::new(row.title.clone())
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(paint.foreground),
                    )
                    .when_some(row.key.clone(), |this, key| {
                        this.child(
                            Label::new(key)
                                .flex_none()
                                .text_xs()
                                .text_color(paint.muted_foreground),
                        )
                    }),
            )
            .child(line(
                secret_origin_id(target),
                row.origin.clone(),
                paint.muted_foreground,
            ))
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(mark(secret_state_mark_id(target), tones.of(row.tone)))
                    .child(line(secret_state_id(target), row.state, paint.foreground)),
            )
            .when_some(row.message.clone(), |this, message| {
                this.child(line(
                    secret_message_id(target),
                    message,
                    paint.muted_foreground,
                ))
            })
            .when_some(row.warning.clone(), |this, warning| {
                // A warning, in the daemon's words: the row's state is its own.
                this.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1p5()
                        .items_start()
                        .child(mark(secret_warning_mark_id(target), tones.warn).mt(px(5.)))
                        .child(line(secret_warning_id(target), warning, tones.warn)),
                )
            })
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new(secret_change_id(target))
                            .label(CHANGE_LABEL)
                            .outline()
                            .small()
                            .accessibility_label(format!("{CHANGE_LABEL} {}", row.title))
                            .disabled(self.edits_disabled),
                    )
                    .when(row.removable, |this| {
                        this.child(
                            Button::new(secret_remove_id(target))
                                .label(REMOVE_LABEL)
                                .outline()
                                .small()
                                .accessibility_label(format!("{REMOVE_LABEL} {}", row.title))
                                .disabled(self.edits_disabled),
                        )
                    }),
            )
            .when_some(error, |this, text| {
                this.child(status_line(
                    secret_row_error_id(target),
                    text,
                    paint.destructive,
                ))
            })
    }
}

/// A line of text in the accessibility tree: a label with its id.
fn line(id: impl Into<ElementId>, text: impl Into<SharedString>, color: Hsla) -> impl IntoElement {
    Label::new(text).id(id).text_xs().text_color(color)
}

/// A line that announces itself (a status): a failure, or a check that goes
/// on.
fn status_line(id: ElementId, text: String, color: Hsla) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Status)
        .test_support()
        .aria_label(text.clone())
        .text_xs()
        .text_color(color)
        .child(text)
}

/// A state's mark, or the warning's: a dot in `color`, beside its word.
fn mark(id: ElementId, color: Hsla) -> impl IntoElement + gpui_kit::Styled {
    div()
        .id(id)
        .test_support()
        .flex_none()
        .size(px(MARK_SIZE))
        .rounded_full()
        .bg(color)
}
