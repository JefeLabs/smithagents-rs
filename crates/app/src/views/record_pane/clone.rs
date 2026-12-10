//! The Record panel's clone: `Clone to <runtime>…` on a repository's record, which asks for a
//! folder of the runtime in a dialog and then clones the record's own address into it.
//!
//! The dialog holds one box, the folder. Enter in it presses nothing, and so does a click
//! outside: only Cancel, Escape and a click on Clone close it. Clone checks the folder as
//! Settings checks the folder of an add, says what is wrong under the box and stays open;
//! so does a record that no longer offers exactly the address the dialog named
//! ([`host_actions`]): nothing is sent, and the dialog says so. Else it closes the dialog
//! and the pane sends the clone checked again. The clone then runs in the pane's command
//! slot, which waits for it as long as the client does ([`clone_wait`]) and which every
//! other action of the pane waits for, the button reading `Cloning <identity>…`. A clone that finished is a notification, and so is
//! a refusal, in the daemon's own sentence ([`clone_error_text`]), and so is no answer. The
//! log holds no identity, address or folder.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::NotificationType;
use gpui_kit::component::{
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    px, AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, WeakEntity, Window,
};
use smithagents_client::ClientError;
use smithagents_core::agent::Repo;

use super::actions::{notify, notify_plain, Command};
use super::{RecordKey, RecordPanel};
use crate::actions_vm::FORM_CANCEL_LABEL;
use crate::hosts_vm::{
    clone_error_text, clone_wait, cloning_text, CLONE_ADDRESS_IN_FOLDER_TEXT, CLONE_LABEL,
    CLONE_RECORD_CHANGED_TEXT,
};
use crate::link::LinkError;
use crate::record_actions_vm::{
    clone_folder_label, clone_label, clone_title, cloned_text, host_action_id, host_actions,
    HostAction, CLONE_FAILED_TITLE, CLONE_FOLDER_HELP,
};
use crate::shell_state::ShellServices;
use crate::theme_adapter::token_paint;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{validate_repo_path_input_in, CLONE_UNSUPPORTED_TEXT, DAEMON_SILENT_TEXT};
use crate::views::command_slot::CommandOutcome;
use crate::views::keys::without_enter;

/// The clone dialog's title, the folder box, the line under it, what is said of a folder the
/// app does not take, and its two buttons.
pub const CLONE_TITLE_ID: &str = "record-clone-title";
pub const CLONE_FOLDER_ID: &str = "record-clone-folder";
pub const CLONE_HELP_ID: &str = "record-clone-help";
pub const CLONE_SAID_ID: &str = "record-clone-said";
pub const CLONE_CANCEL_ID: &str = "record-clone-cancel";
pub const CLONE_CONFIRM_ID: &str = "record-clone-confirm";

/// The dialog's width.
const DIALOG_WIDTH: f32 = 480.;

/// A clone as its button was drawn: the record, and its identity and address as
/// [`host_actions`] gave them.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CloneOffer {
    record: RecordKey,
    identity: String,
    address: String,
}

/// An identity as the app shows it.
fn shown_identity(identity: &str) -> String {
    shown_text(identity, MAX_SHOWN_LABEL_CHARS)
}

impl RecordPanel {
    /// The clone the selected record offers now ([`host_actions`]), if any.
    fn offered_clone(&self, cx: &App) -> Option<CloneOffer> {
        let plugins_state = self.services.plugins.read(cx);
        let record = plugins_state.selected_record()?;
        let resource = plugins_state
            .plugins()
            .resource(&record.plugin_id, &record.resource);
        let shape = resource.and_then(|resource| resource.shape.as_deref());
        let fields = resource.map_or(&[][..], |resource| resource.fields.as_slice());
        let hosts = self.services.hosts.read(cx).repo_hosts();
        host_actions(&record.item, shape, fields, hosts)
            .into_iter()
            .find_map(|action| match action {
                HostAction::Clone { identity, address } => Some(CloneOffer {
                    record: RecordKey::of(record),
                    identity,
                    address,
                }),
                HostAction::CreateIntent
                | HostAction::StartAgent { .. }
                | HostAction::OpenAgent { .. }
                | HostAction::OpenIntent { .. } => None,
            })
    }

    /// `Clone to <runtime>…` for `action`, the clone `record` offers: disabled while a command
    /// waits (one at a time), and `Cloning <identity>…` and loading while it is this record's
    /// clone. `None` for any other action.
    pub(super) fn clone_button(
        &self,
        record: &RecordKey,
        action: &HostAction,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let HostAction::Clone { identity, address } = action else {
            return None;
        };
        let offer = CloneOffer {
            record: record.clone(),
            identity: identity.clone(),
            address: address.clone(),
        };
        let waits = self.waits_for(Command::Clone, record);
        let label = if waits {
            cloning_text(&shown_identity(identity))
        } else {
            clone_label(self.services.meta.read(cx).runtime_name())
        };
        Some(
            Button::new(host_action_id(action))
                .label(label)
                .outline()
                .small()
                .track_focus(&self.clone_focus)
                .disabled(self.command_slot.is_busy())
                .loading(waits)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.ask_to_clone(&offer, window, cx);
                }))
                .into_any_element(),
        )
    }

    /// `Clone to <runtime>…` as `offer`: opens the dialog about that record's clone. Nothing
    /// while a command waits, nor unless the selected record still offers exactly that clone.
    fn ask_to_clone(&mut self, offer: &CloneOffer, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_slot.is_busy() {
            return;
        }
        if self.offered_clone(cx).as_ref() != Some(offer) {
            tracing::debug!("the record's clone changed since its button was drawn; nothing asked");
            return;
        }
        tracing::debug!("a record's clone asked for a folder");
        let runtime = self.services.meta.read(cx).runtime_name().to_owned();
        // The kit gives the focus back to what had it when the dialog opened; a press of the
        // mouse does not move it to the button.
        self.clone_focus.focus(window, cx);
        open(
            self.services.clone(),
            cx.entity().downgrade(),
            offer.clone(),
            &runtime,
            window,
            cx,
        );
    }

    /// Clones what the dialog named into `folder`: the address the record offers now, and
    /// only when it is `offer`. Nothing while another command waits.
    fn clone_into(
        &mut self,
        offer: &CloneOffer,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.command_slot.is_busy() {
            tracing::debug!("a command is already in flight");
            return;
        }
        let Some(current) = self.offered_clone(cx).filter(|current| current == offer) else {
            tracing::debug!("the record's clone changed since it was asked; nothing sent");
            return;
        };
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.host_commands()
                    .map(|commands| commands.clone_repo(&folder, &current.address)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            let text = clone_error_text(&LinkError::NotConnected);
            notify(
                NotificationType::Error,
                CLONE_FAILED_TITLE,
                text,
                window,
                cx,
            );
            return;
        };
        tracing::debug!("cloning a record's repository");
        let identity = shown_identity(&current.identity);
        let shown_folder = shown_text(&folder.to_string_lossy(), MAX_SHOWN_MESSAGE_CHARS);
        self.command_slot.spawn_in(
            |this| &mut this.command_slot,
            (current.record, Command::Clone),
            clone_wait(timeout),
            command,
            window,
            cx,
            move |this, _, outcome, window, cx| {
                this.finish_clone(&identity, &shown_folder, outcome, window, cx);
            },
        );
    }

    /// `outcome` is [`CommandOutcome::TimedOut`] or [`CommandOutcome::Disconnected`] when the
    /// daemon did not answer in time or the connection dropped.
    fn finish_clone(
        &mut self,
        identity: &str,
        folder: &str,
        outcome: CommandOutcome<Repo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(_) => {
                tracing::debug!("a record's repository was cloned");
                notify_plain(
                    NotificationType::Success,
                    cloned_text(identity, folder),
                    window,
                    cx,
                );
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!("the daemon did not answer a clone in time");
                notify(
                    NotificationType::Error,
                    CLONE_FAILED_TITLE,
                    DAEMON_SILENT_TEXT,
                    window,
                    cx,
                );
            }
            CommandOutcome::Error(e) => {
                log_clone_error(&e);
                notify(
                    NotificationType::Error,
                    CLONE_FAILED_TITLE,
                    clone_error_text(&e),
                    window,
                    cx,
                );
            }
        }
        cx.notify();
    }
}

/// Logs a refused clone: the code only for the daemon's refusal, because its message can
/// quote an address.
fn log_clone_error(e: &LinkError) {
    match e {
        LinkError::Client(ClientError::Api { status, code, .. }) => {
            tracing::warn!(status, %code, "the daemon refused a record's clone");
        }
        other => {
            tracing::warn!(error = %other.logged(), "cannot clone a record's repository");
        }
    }
}

/// Opens the dialog that asks for the folder `offer`'s repository is cloned into, on
/// `runtime`; Clone hands it to `pane`.
fn open(
    services: ShellServices,
    pane: WeakEntity<RecordPanel>,
    offer: CloneOffer,
    runtime: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let title: SharedString = clone_title(&shown_identity(&offer.identity)).into();
    let folder_label: SharedString = clone_folder_label(runtime).into();
    let folder = cx.new(|cx| InputState::new(window, cx));
    let dialog = cx.new(|cx| CloneDialog::new(services, pane, offer, folder_label, folder, cx));
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_dialog(window, cx, move |dialog_frame, window, cx| {
        // The builder runs again whenever the dialog layer rebuilds: focus the box only on
        // the first run.
        if first_build.replace(false) {
            let folder = dialog.read(cx).folder.clone();
            folder.update(cx, |input, cx| input.focus(window, cx));
        }
        let content = dialog.clone();
        dialog_frame
            .width(px(DIALOG_WIDTH))
            .close_button(false)
            // A click outside does not close it: what was typed is not lost to a stray click.
            .overlay_closable(false)
            // Enter dispatches the dialog's `Confirm`, which runs this: it clones nothing.
            .on_ok(|_, _, _| false)
            .title(
                Label::new(title.clone())
                    .id(CLONE_TITLE_ID)
                    .text_color(cx.theme().popover_foreground),
            )
            .content(move |body, _, _| body.child(content.clone()))
    });
}

/// The dialog's body: the folder box, what is said under it and its two buttons.
struct CloneDialog {
    services: ShellServices,
    pane: WeakEntity<RecordPanel>,
    offer: CloneOffer,
    folder_label: SharedString,
    folder: Entity<InputState>,
    said: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl CloneDialog {
    fn new(
        services: ShellServices,
        pane: WeakEntity<RecordPanel>,
        offer: CloneOffer,
        folder_label: SharedString,
        folder: Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.subscribe(&folder, |this, _, event: &InputEvent, cx| match event {
                // What was said is about what was typed.
                InputEvent::Change => {
                    if this.said.take().is_some() {
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } | InputEvent::Focus | InputEvent::Blur => {}
            }),
        ];
        Self {
            services,
            pane,
            offer,
            folder_label,
            folder,
            said: None,
            _subscriptions: subscriptions,
        }
    }

    /// Whether the record shown still offers exactly the clone this dialog was opened for.
    fn offer_stands(&self, cx: &App) -> bool {
        self.pane
            .upgrade()
            .is_some_and(|pane| pane.read(cx).offered_clone(cx).as_ref() == Some(&self.offer))
    }

    /// What Clone sends: the offer and the folder, as Settings reads the folder of an add; or
    /// nothing, with the line under the box saying why: the record no longer offers the same
    /// clone (it or the hosts changed since the dialog opened), or the box holds what it does
    /// not take.
    fn collect(&mut self, cx: &mut Context<Self>) -> Option<(CloneOffer, PathBuf)> {
        if !self.offer_stands(cx) {
            tracing::debug!("the record's clone changed since the dialog opened; nothing sent");
            self.said = Some(CLONE_RECORD_CHANGED_TEXT.into());
            cx.notify();
            return None;
        }
        let raw = self.folder.read(cx).value();
        let home = self.services.connection.read(cx).repo_path_home(cx);
        match validate_repo_path_input_in(&raw, home.as_deref()) {
            Ok(folder) => Some((self.offer.clone(), folder)),
            Err(text) => {
                tracing::debug!("a clone's folder refused");
                // The shared sentence points to a choice this dialog does not have.
                let text = if text == CLONE_UNSUPPORTED_TEXT {
                    CLONE_ADDRESS_IN_FOLDER_TEXT
                } else {
                    text
                };
                self.said = Some(text.into());
                cx.notify();
                None
            }
        }
    }
}

impl Render for CloneDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let destructive = token_paint(native, "destructive", cx);
        let muted = cx.theme().muted_foreground;
        let (dialog, pane) = (cx.entity().downgrade(), self.pane.clone());
        // Enter never clones: only a click, or Space once the focus is on it.
        let clone = without_enter(
            Button::new(CLONE_CONFIRM_ID)
                .label(CLONE_LABEL)
                .primary()
                .on_click(move |_, window, cx| {
                    let taken = dialog
                        .update(cx, |dialog, cx| dialog.collect(cx))
                        .ok()
                        .flatten();
                    if let Some((offer, folder)) = taken {
                        let _ = pane.update(cx, |pane, cx| {
                            pane.clone_into(&offer, folder, window, cx);
                        });
                        window.close_dialog(cx);
                    }
                }),
        );
        let cancel = Button::new(CLONE_CANCEL_ID)
            .label(FORM_CANCEL_LABEL)
            .outline()
            .on_click(|_, window, cx| window.close_dialog(cx));
        v_flex()
            .w_full()
            .gap_1p5()
            .child(
                Label::new(self.folder_label.clone())
                    .text_xs()
                    .text_color(muted),
            )
            .child(
                Input::new(&self.folder)
                    .id(CLONE_FOLDER_ID)
                    .aria_label(self.folder_label.clone())
                    .small(),
            )
            .child(
                Label::new(CLONE_FOLDER_HELP)
                    .id(CLONE_HELP_ID)
                    .text_xs()
                    .text_color(muted),
            )
            .children(self.said.clone().map(|said| {
                Label::new(said)
                    .id(CLONE_SAID_ID)
                    .text_xs()
                    .text_color(destructive)
            }))
            .child(DialogFooter::new().child(cancel).child(clone))
    }
}
