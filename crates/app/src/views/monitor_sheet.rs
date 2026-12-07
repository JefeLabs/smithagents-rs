//! The monitor's sheet: a table's filter saved as a monitor, or a person's
//! monitor edited ([`open`]).
//!
//! The sheet shows its title, the two lines of context, the `Alert on` choice
//! and the form of the kind chosen ([`crate::monitor_form_vm::fields_for`]).
//! A change of kind builds the form again: every box already typed into goes
//! over to the new form by its key, as typed, valid or not.
//!
//! - **Save checks first.** Every problem is drawn under its field and
//!   nothing is sent. Otherwise one create (an update for an edit) goes to the
//!   daemon, the button is off while it is out, and the answer closes the
//!   sheet, goes to the model and is said in the status bar.
//! - **A refusal stays in the sheet,** as the daemon gave it, with every box
//!   as it was typed.
//! - **A create is not idempotent.** A second Save while one is out sends
//!   nothing. A create that got no answer, or whose connection dropped, may or
//!   may not have been made: the sheet says to look in Alerts, stays open,
//!   and marks the model's lists stale so the watch reads them within its gap.
//!   After a create's silence Save stays off for good (as an action's form
//!   does); an update may be sent again. Nothing is ever created twice.
//! - **A save that is out cannot be closed:** `Cancel` is off and Escape does
//!   nothing until the answer or the timeout, so no answer is lost.
//! - **Enter saves nothing and an outside click closes nothing:** what was
//!   typed is not lost to a stray key or click. Escape and `Cancel` close it.
//!
//! The log holds the monitor's id, its kind, and a refusal's status and code:
//! never its name, its filter or its message.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, px, App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, WeakEntity, Window,
};
use smithagents_core::monitor::MonitorKind;

use crate::form_vm::Entry;
use crate::model::{Action, Connection};
use crate::monitor_form_vm::{
    fields_for, kind_label, new_monitor, saved_text, start_entries, MonitorDraft, ALERT_ON_LABEL,
    CANCEL_LABEL, CREATE_SILENT_TEXT, EDIT_TITLE, KEY_HOLD, KEY_MESSAGE, KEY_RENOTIFY,
    MESSAGE_HELP, SAVE_AS_MONITOR_TITLE, SAVE_BUTTON_LABEL, SAVE_CHANGES_LABEL, WAIT_HELP,
};
use crate::shell_state::{ConnectionEvent, ShellDispatcher, ShellServices};
use crate::theme_adapter::token_paint;
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, StatusMessage, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::input_form::{menu_entry, InputForm};
use crate::views::keys::without_enter;

/// The sheet's content, which holds the parts below.
pub const MONITOR_SHEET_ID: &str = "monitor-sheet";
pub const MONITOR_SHEET_TITLE_ID: &str = "monitor-sheet-title";
/// The `Alert on` choice's button.
pub const MONITOR_SHEET_KIND_ID: &str = "monitor-sheet-kind";
/// The two lines of context, one element that reads them joined by a line break.
pub const MONITOR_SHEET_CONTEXT_ID: &str = "monitor-sheet-context";
pub const MONITOR_SHEET_SAVE_ID: &str = "monitor-sheet-save";
pub const MONITOR_SHEET_CANCEL_ID: &str = "monitor-sheet-cancel";
/// The daemon's sentence, or the silent one.
pub const MONITOR_SHEET_NOTE_ID: &str = "monitor-sheet-note";

/// How wide the sheet is.
const SHEET_WIDTH: f32 = 520.;

/// Element id of the entry of the `Alert on` menu for `kind`.
pub fn monitor_sheet_kind_choice_id(kind: MonitorKind) -> ElementId {
    let name = match kind {
        MonitorKind::Each => "each",
        MonitorKind::Count => "count",
    };
    ElementId::Name(format!("monitor-sheet-kind-{name}").into())
}

/// Opens the sheet for `draft`: the filter of a table to save as a monitor,
/// or a person's monitor to edit.
pub fn open(services: ShellServices, draft: MonitorDraft, window: &mut Window, cx: &mut App) {
    let title: SharedString = if draft.edit_of.is_some() {
        EDIT_TITLE
    } else {
        SAVE_AS_MONITOR_TITLE
    }
    .into();
    tracing::debug!(
        kind = ?draft.entries.kind,
        edit = draft.edit_of.is_some(),
        "a monitor's sheet opens"
    );
    let sheet = cx.new(|cx| MonitorSheet::new(services, draft, window, cx));
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_dialog(window, cx, move |dialog, window, cx| {
        // The builder runs again whenever the dialog layer rebuilds: focus
        // the first box only on the first run.
        if first_build.replace(false) {
            let input = sheet.read(cx).input.clone();
            input.update(cx, |input, cx| input.focus_first(window, cx));
        }
        let closed = |sheet: &Entity<MonitorSheet>| {
            let sheet = sheet.downgrade();
            move |cx: &mut App| {
                let _ = sheet.update(cx, |sheet, _| sheet.closed = true);
            }
        };
        let on_close = closed(&sheet);
        let weak = sheet.downgrade();
        let content = sheet.clone();
        dialog
            .width(px(SHEET_WIDTH))
            .close_button(false)
            // A click outside the sheet does not close it: what was typed is
            // not lost to a stray click. Escape and `Cancel` close it.
            .overlay_closable(false)
            // Enter, in a box or anywhere, dispatches the dialog's `Confirm`,
            // which runs this: it saves nothing.
            .on_ok(|_, _, _| false)
            // Escape closes it, but not while a save is out: its answer
            // (a monitor that may have been made) would be lost.
            .on_cancel(move |_, _, cx| {
                weak.update(cx, |sheet, _| {
                    let closes = !sheet.saving.is_busy();
                    sheet.closed |= closes;
                    closes
                })
                .unwrap_or(true)
            })
            .on_close(move |_, _, cx| on_close(cx))
            .title(
                Label::new(title.clone())
                    .id(MONITOR_SHEET_TITLE_ID)
                    .text_color(cx.theme().popover_foreground),
            )
            .content(move |body, _, _| body.child(content.clone()))
    });
}

/// What the dialog draws.
struct MonitorSheet {
    services: ShellServices,
    draft: MonitorDraft,
    kind: MonitorKind,
    input: Entity<InputForm>,
    /// Every box typed into so far, by key, from the forms a change of kind
    /// replaced: what a form that comes back starts with.
    carried: HashMap<String, Entry>,
    /// What was said last: a refusal, or that no answer came.
    note: Option<SharedString>,
    /// The save that is out.
    saving: CommandSlot,
    /// A create got no answer: it may have been made, so Save stays off (an
    /// update is idempotent and may be sent again).
    silent: bool,
    /// The dialog is gone.
    closed: bool,
    _subscriptions: Vec<Subscription>,
}

impl MonitorSheet {
    fn new(
        services: ShellServices,
        draft: MonitorDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let kind = draft.entries.kind;
        let input = build_form(
            &services,
            kind,
            start_entries(kind, &draft.entries),
            window,
            cx,
        );
        // A dropped connection ends the wait of the save that is out: it may
        // or may not have been made.
        let subscriptions = vec![cx.subscribe(
            &services.connection,
            |this, _, event: &ConnectionEvent, _| {
                if matches!(event, ConnectionEvent::Dropped) && this.saving.is_busy() {
                    tracing::warn!("the connection dropped while a monitor was saved");
                    this.saving.give_up();
                }
            },
        )];
        Self {
            services,
            draft,
            kind,
            input,
            carried: HashMap::new(),
            note: None,
            saving: CommandSlot::new(),
            silent: false,
            closed: false,
            _subscriptions: subscriptions,
        }
    }

    /// Builds the form again for `kind`: the boxes typed into so far go over
    /// by their key, the others start as the draft has them.
    fn set_kind(&mut self, kind: MonitorKind, window: &mut Window, cx: &mut Context<Self>) {
        if kind == self.kind || self.saving.is_busy() || self.silent {
            return;
        }
        let typed = self.input.read(cx).entries(cx);
        for (field, entry) in fields_for(self.kind).into_iter().zip(typed) {
            self.carried.insert(field.key, entry);
        }
        let entries = fields_for(kind)
            .into_iter()
            .zip(start_entries(kind, &self.draft.entries))
            .map(|(field, start)| self.carried.get(&field.key).cloned().unwrap_or(start))
            .collect();
        self.kind = kind;
        self.input = build_form(&self.services, kind, entries, window, cx);
        self.note = None;
        cx.notify();
    }

    /// Checks the boxes and, when they are fine, sends the save.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving.is_busy() || self.silent {
            return;
        }
        let values = match self.input.read(cx).values(cx) {
            Ok(values) => values,
            Err(problems) => {
                self.input
                    .update(cx, |input, cx| input.show_problems(problems, cx));
                return;
            }
        };
        let new = match new_monitor(&self.draft, self.kind, &values) {
            Ok(new) => new,
            Err(problems) => {
                self.input
                    .update(cx, |input, cx| input.show_problems(problems, cx));
                return;
            }
        };
        self.note = None;
        let (future, timeout) = {
            let conn = self.services.connection.read(cx);
            let connected = conn.connection() == Connection::Connected;
            let future = conn
                .monitor_commands()
                .filter(|_| connected)
                .map(|commands| match &self.draft.edit_of {
                    Some(id) => commands.update_monitor(id.clone(), new.clone()),
                    None => commands.create_monitor(new.clone()),
                });
            (future, conn.command_timeout())
        };
        let Some(future) = future else {
            self.note = Some(NOT_CONNECTED_TEXT.into());
            cx.notify();
            return;
        };
        match &self.draft.edit_of {
            Some(id) => tracing::debug!(id = %id, kind = ?self.kind, "a monitor's change is sent"),
            None => tracing::debug!(kind = ?self.kind, "a new monitor is sent"),
        }
        self.saving.spawn_in(
            |this| &mut this.saving,
            (),
            timeout,
            future,
            window,
            cx,
            |this, (), outcome, window, cx| this.finished(outcome, window, cx),
        );
    }

    fn finished(
        &mut self,
        outcome: CommandOutcome<smithagents_core::monitor::Monitor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(monitor) => {
                tracing::debug!(id = %monitor.id, kind = ?monitor.kind, "a monitor was saved");
                let said = saved_text(&monitor.label);
                ShellDispatcher::dispatch(&self.services, Action::MonitorUpserted(monitor), cx);
                self.services.chrome.update(cx, |chrome, cx| {
                    chrome.set_status(StatusMessage::info(said), false, cx);
                });
                if !self.closed {
                    window.close_dialog(cx);
                }
            }
            CommandOutcome::Error(error) => {
                tracing::warn!(error = %error.logged(), "a monitor was refused");
                let text = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
                self.note = Some(text.into());
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!("the daemon did not answer a monitor's save in time");
                self.note = Some(CREATE_SILENT_TEXT.into());
                self.silent = self.draft.edit_of.is_none();
                // A person sees whether it exists: the watch reads the lists.
                ShellDispatcher::dispatch(&self.services, Action::MonitorsStale, cx);
            }
        }
        cx.notify();
    }
}

/// The form of `kind`, its boxes starting from `entries`, with the help the
/// texts table puts under the waits and the message.
fn build_form(
    services: &ShellServices,
    kind: MonitorKind,
    entries: Vec<Entry>,
    window: &mut Window,
    cx: &mut Context<MonitorSheet>,
) -> Entity<InputForm> {
    let services = services.clone();
    cx.new(|cx| {
        let mut form = InputForm::with_entries(services, fields_for(kind), entries, window, cx);
        form.set_help(KEY_HOLD, WAIT_HELP, cx);
        form.set_help(KEY_RENOTIFY, WAIT_HELP, cx);
        form.set_help(KEY_MESSAGE, MESSAGE_HELP, cx);
        form
    })
}

/// The `Alert on` menu: the two kinds; choosing one builds the form again.
fn kind_menu(
    mut menu: PopupMenu,
    chosen: MonitorKind,
    sheet: &WeakEntity<MonitorSheet>,
) -> PopupMenu {
    for kind in [MonitorKind::Each, MonitorKind::Count] {
        let sheet = sheet.clone();
        menu = menu.item(
            menu_entry(
                monitor_sheet_kind_choice_id(kind),
                kind_label(kind).to_owned(),
            )
            .checked(kind == chosen)
            .on_click(move |_, window, cx| {
                let _ = sheet.update(cx, |sheet, cx| sheet.set_kind(kind, window, cx));
            }),
        );
    }
    menu
}

impl MonitorSheet {
    /// The two lines of context, one element named by both.
    fn context(&self, muted: gpui_kit::Hsla) -> impl IntoElement {
        let joined = SharedString::from(self.draft.context.join("\n"));
        v_flex()
            .id(MONITOR_SHEET_CONTEXT_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(joined)
            .w_full()
            .gap_1()
            .children(self.draft.context.iter().map(|line| {
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(SharedString::from(line.clone()))
            }))
    }

    /// The `Alert on` choice: its label above a button that opens the menu.
    fn kind_choice(&self, muted: gpui_kit::Hsla, cx: &mut Context<Self>) -> impl IntoElement {
        let (kind, sheet) = (self.kind, cx.entity().downgrade());
        let trigger = Button::new(MONITOR_SHEET_KIND_ID)
            .label(kind_label(kind))
            .accessibility_label(ALERT_ON_LABEL)
            .outline()
            .small()
            .dropdown_caret(true)
            // Off while a save is out, and after a create that got no answer:
            // a change of kind clears the note, and the sentence must stay.
            .disabled(self.saving.is_busy() || self.silent);
        v_flex()
            .w_full()
            .gap_1p5()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(muted)
                    .child(ALERT_ON_LABEL),
            )
            .child(div().child(crate::views::overlay::dropdown_menu(
                trigger,
                move |menu, _, _| kind_menu(menu, kind, &sheet),
            )))
    }

    /// `Cancel` and the save button; Enter never presses the save button.
    fn buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let submittable =
            !self.saving.is_busy() && !self.silent && self.input.read(cx).can_submit();
        let label = if self.draft.edit_of.is_some() {
            SAVE_CHANGES_LABEL
        } else {
            SAVE_BUTTON_LABEL
        };
        let save = without_enter(
            Button::new(MONITOR_SHEET_SAVE_ID)
                .label(label)
                .primary()
                .disabled(!submittable)
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
        );
        let cancel = Button::new(MONITOR_SHEET_CANCEL_ID)
            .label(CANCEL_LABEL)
            .outline()
            .disabled(self.saving.is_busy())
            .on_click(cx.listener(|this, _, window, cx| {
                this.closed = true;
                window.close_dialog(cx);
            }));
        h_flex()
            .w_full()
            .gap_2()
            .justify_end()
            .child(cancel)
            .child(save)
    }
}

impl Render for MonitorSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let muted = token_paint(native, "muted-foreground", cx);
        let destructive = token_paint(native, "destructive", cx);
        let note = self.note.clone().map(|note| {
            Label::new(note.clone())
                .id(MONITOR_SHEET_NOTE_ID)
                .text_sm()
                .text_color(destructive)
        });
        v_flex()
            .id(MONITOR_SHEET_ID)
            .test_support()
            .w_full()
            .gap_3()
            .child(self.context(muted))
            .child(self.kind_choice(muted, cx))
            .child(self.input.clone())
            .children(note)
            .child(self.buttons(cx))
    }
}
