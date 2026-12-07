//! The Sign-ins section, between Agent defaults and Secrets: which runtime it
//! is about, what the runtime's daemon is signed in to ([`SignInRows`]),
//! Check all, and how often the daemon checks.
//!
//! [`SignInsSection`] sends the section's commands (the overview read again
//! when it comes into view, Check all, Check every) one at a time; each
//! row's own Check now is [`SignInRows`]'s.

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::{v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, AppContext as _, Context, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, WeakEntity, Window,
};
use smithagents_core::sign_ins::INTERVAL_CHOICES;

use super::agent_defaults::{menu_entry, UNAVAILABLE_LABEL};
use super::radio_group::Paint;
use super::sign_in_assign::{AssignForm, AssignFormEvent, FormKind, FormStart};
use crate::model::Connection;
use crate::secrets_vm::CHECKING_LABEL;
use crate::shell_state::{
    AppearanceState, ChromeState, ConnectionEvent, ConnectionState, RightView, ShellServices,
    SignInsState, WorkspaceMeta,
};
use crate::sign_ins_vm::{CHECK_ALL_LABEL, SIGN_INS_NOT_SAID_TEXT};
use crate::view_models::{SettingsSection, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::overlay::dropdown_menu;
use crate::views::rail::RailEntry;
use crate::views::sign_ins::{
    heard, link_command, Asked, ErrorLine, Heard, SignInPlace, SignInRowEvent, SignInRows,
};
use crate::workspace_vm::{runtime_shown_name, shown_runtime_line, THIS_COMPUTER};

pub const SIGN_INS_RUNTIME_ID: &str = "sign-ins-runtime";
pub const SIGN_INS_INTRO_ID: &str = "sign-ins-intro";
pub const SIGN_INS_UNKNOWN_ID: &str = "sign-ins-unknown";
pub const SIGN_INS_CHECK_EVERY_ID: &str = "sign-ins-check-every";
pub const SIGN_INS_INTERVAL_ID: &str = "sign-ins-interval";
pub const SIGN_INS_INTERVAL_NOTE_ID: &str = "sign-ins-interval-note";
pub const SIGN_INS_CHECK_ALL_ID: &str = "sign-ins-check-all";
pub const SIGN_INS_CHECK_ERROR_ID: &str = "sign-ins-check-error";
pub const AGENTS_GROUP_ID: &str = "sign-ins-agents";
pub const OTHERS_GROUP_ID: &str = "sign-ins-others";
pub const NO_PLUGIN_SIGN_INS_ID: &str = "sign-ins-no-plugin";
/// The Assign form, under its row.
pub const ASSIGN_FORM_ID: &str = "sign-ins-assign-form";
/// Keep it's small form, under its row.
pub const KEEP_FORM_ID: &str = "sign-ins-keep-form";
/// Renew…'s small form, under its row.
pub const RENEW_FORM_ID: &str = "sign-ins-renew-form";
/// Its How: the choices as a radio group.
pub const ASSIGN_HOW_ID: &str = "sign-ins-assign-how";
/// The sentences under the chosen choice.
pub const ASSIGN_CHOICE_HELP_ID: &str = "sign-ins-assign-choice-help";
/// Its Points to, while a token or a key is chosen.
pub const ASSIGN_POINTS_TO_ID: &str = "sign-ins-assign-points-to";
/// The field of the pointer.
pub const ASSIGN_FIELD_INPUT_ID: &str = "sign-ins-assign-field";
pub const ASSIGN_LABEL_INPUT_ID: &str = "sign-ins-assign-label";
pub const ASSIGN_MADE_ON_INPUT_ID: &str = "sign-ins-assign-made-on";
/// What leaving the own folder costs.
pub const ASSIGN_LEAVING_ID: &str = "sign-ins-assign-leaving";
/// `Save removes … from Secrets.`
pub const ASSIGN_REMOVES_ID: &str = "sign-ins-assign-removes";
pub const ASSIGN_SAVE_ID: &str = "sign-ins-assign-save";
pub const ASSIGN_CANCEL_ID: &str = "sign-ins-assign-cancel";
/// The daemon's sentence about a Save that failed, or that goes on.
pub const ASSIGN_ERROR_ID: &str = "sign-ins-assign-error";
/// Under the error of a Save that stopped part way.
pub const ASSIGN_HALF_DONE_ID: &str = "sign-ins-assign-half-done";
/// Under agy's machine choice.
pub const ASSIGN_FAQ_ID: &str = "sign-ins-assign-faq";
/// What the pointer field and the label say of themselves.
pub const ASSIGN_FIELD_NOTE_ID: &str = "sign-ins-assign-field-note";
pub const ASSIGN_REMOTE_NOTE_ID: &str = "sign-ins-assign-remote-note";
pub const ASSIGN_LABEL_HELP_ID: &str = "sign-ins-assign-label-help";
pub const ASSIGN_FIELD_PROBLEM_ID: &str = "sign-ins-assign-field-problem";

pub const SIGN_INS_INTRO: &str = "What this runtime's daemon is signed in to. SmithAgents keeps no credential: each sign-in is kept by the program it was made with, or found through a pointer in Secrets.";
pub const CHECK_EVERY_LABEL: &str = "Check every";
pub const INTERVAL_NOTE: &str =
    "Checks spend nothing: the daemon never runs an agent's turn to check.";
pub const AGENTS_CAPTION: &str = "Agents";
pub const OTHERS_CAPTION: &str = "Plugins and providers";
pub const NO_PLUGIN_SIGN_INS_TEXT: &str = "No plugin needs a sign-in.";

/// Element id of `mins`' entry in the Check every menu (`None` is Only when
/// asked).
pub fn interval_item_id(mins: Option<u32>) -> ElementId {
    ElementId::Name(match mins {
        None => "sign-ins-interval-none".into(),
        Some(n) => format!("sign-ins-interval-{n}").into(),
    })
}

/// How often the daemon checks, as the button and the menu say it: `5
/// minutes`, `1 hour`, `24 hours`, `Only when asked`.
pub fn interval_label(mins: Option<u32>) -> String {
    match mins {
        None => "Only when asked".to_owned(),
        Some(1) => "1 minute".to_owned(),
        Some(n) if n >= 60 && n % 60 == 0 => match n / 60 {
            1 => "1 hour".to_owned(),
            hours => format!("{hours} hours"),
        },
        Some(n) => format!("{n} minutes"),
    }
}

/// A command of the section that is in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SectionBusy {
    CheckAll,
    Interval,
}

fn is_in_view(chrome: &ChromeState, cx: &App) -> bool {
    chrome.right_dock_open()
        && chrome.right_view(cx) == RightView::Entry(RailEntry::Settings)
        && chrome.settings_section_expanded(SettingsSection::SignIns)
}

/// The Assign form, or a small one, open under a row, and what listens to it.
struct OpenForm {
    /// The wire id of the row it is under.
    id: String,
    kind: FormKind,
    form: Entity<AssignForm>,
    _subscription: Subscription,
}

pub struct SignInsSection {
    services: ShellServices,
    appearance: Entity<AppearanceState>,
    sign_ins: Entity<SignInsState>,
    chrome: Entity<ChromeState>,
    connection: Entity<ConnectionState>,
    meta: Entity<WorkspaceMeta>,
    rows: Entity<SignInRows>,
    slot: CommandSlot<SectionBusy>,
    refresh_slot: CommandSlot<()>,
    in_view: bool,
    error: Option<ErrorLine>,
    /// The one form open at a time, under its row.
    form: Option<OpenForm>,
    _subscriptions: Vec<Subscription>,
}

impl SignInsSection {
    /// Takes its entities from `services`, as [`SignInRows::new`] does.
    pub fn new(services: &ShellServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows = {
            let services = services.clone();
            cx.new(|cx| SignInRows::new(SignInPlace::Settings, services, cx))
        };
        let (appearance, sign_ins, chrome, connection, meta) = (
            services.appearance.clone(),
            services.sign_ins.clone(),
            services.chrome.clone(),
            services.connection.clone(),
            services.meta.clone(),
        );
        let in_view = is_in_view(chrome.read(cx), cx);
        let subscriptions = vec![
            cx.observe(&appearance, |_, _, cx| cx.notify()),
            cx.observe(&meta, |_, _, cx| cx.notify()),
            cx.observe(&sign_ins, |this, _, cx| {
                // The rows changed: "the daemon is still working on it" has
                // been answered. A refusal stays until the next command.
                if this.error.as_ref().is_some_and(ErrorLine::goes_on) {
                    this.error = None;
                }
                cx.notify();
            }),
            cx.observe_in(&chrome, window, |this, _, window, cx| {
                this.notice_in_view(window, cx);
            }),
            cx.observe(&connection, |_, _, cx| cx.notify()),
            cx.observe(&services.secrets, |_, _, cx| cx.notify()),
            cx.subscribe(&connection, |this, _, event: &ConnectionEvent, cx| {
                if matches!(event, ConnectionEvent::Dropped) {
                    this.error = None;
                    if this.slot.give_up() {
                        tracing::warn!("the connection dropped while a sign-ins command waited");
                    }
                    let _ = this.refresh_slot.cancel();
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &rows,
                window,
                |this, _, event: &SignInRowEvent, window, cx| match event {
                    SignInRowEvent::Assign(id) => this.open_form(id, FormKind::Assign, window, cx),
                    SignInRowEvent::KeepIt(id) => this.open_form(id, FormKind::KeepIt, window, cx),
                    SignInRowEvent::Renew(id) => this.open_form(id, FormKind::Renew, window, cx),
                },
            ),
        ];
        Self {
            services: services.clone(),
            form: None,
            appearance,
            sign_ins,
            chrome,
            connection,
            meta,
            rows,
            slot: CommandSlot::new(),
            refresh_slot: CommandSlot::new(),
            in_view,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    fn connected(&self, cx: &App) -> bool {
        self.connection.read(cx).connection() == Connection::Connected
    }

    /// Assign… or Change…, Keep it or Renew… on the row `id`: its form
    /// opens under it and closes the one open before; pressed again on the
    /// same row, the form takes the focus.
    fn open_form(&mut self, id: &str, kind: FormKind, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self
            .form
            .as_ref()
            .filter(|open| open.id == id && open.kind == kind)
        {
            open.form.update(cx, |form, cx| form.focus(window, cx));
            return;
        }
        // A form whose Save is waiting keeps its refusal to show: no other
        // form takes its place until the daemon answers.
        if self
            .form
            .as_ref()
            .is_some_and(|open| open.form.read(cx).is_busy())
        {
            return;
        }
        let Some(start) = FormStart::of(&self.services, id, kind, cx) else {
            return;
        };
        let services = self.services.clone();
        let owned = id.to_owned();
        let form = cx.new(|cx| AssignForm::new(owned, start, &services, window, cx));
        let subscription = cx.subscribe_in(
            &form,
            window,
            |this, _, event: &AssignFormEvent, window, cx| {
                let AssignFormEvent::Closed { focus_row } = event;
                this.close_form(*focus_row, window, cx);
            },
        );
        tracing::debug!("opened the assign form");
        self.form = Some(OpenForm {
            id: id.to_owned(),
            kind,
            form: form.clone(),
            _subscription: subscription,
        });
        let (id, view) = (id.to_owned(), form.into());
        self.rows
            .update(cx, |rows, cx| rows.set_under_row(Some((id, view)), cx));
    }

    /// The open form is done: nothing is drawn under any row, and the
    /// focus goes back to its row's button when asked.
    fn close_form(&mut self, focus_row: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.form.take() else {
            return;
        };
        tracing::debug!("closed the assign form");
        self.rows.update(cx, |rows, cx| {
            rows.set_under_row(None, cx);
            if focus_row {
                rows.focus_form_button(open.kind.button(), &open.id, window, cx);
            }
        });
        cx.notify();
    }

    fn notice_in_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_view = is_in_view(self.chrome.read(cx), cx);
        let came_into_view = in_view && !self.in_view;
        self.in_view = in_view;
        if came_into_view && self.connected(cx) {
            self.refresh(window, cx);
        }
    }

    /// Reads the overview again; the link sends it, and a failure shows
    /// nowhere.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            (
                conn.sign_in_commands()
                    .map(|commands| commands.refresh_sign_ins()),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            tracing::debug!("no link to read the sign-ins through");
            return;
        };
        tracing::debug!("reading the sign-ins again");
        self.refresh_slot.spawn_in(
            |this| &mut this.refresh_slot,
            (),
            timeout,
            command,
            window,
            cx,
            |_, (), outcome, _, _| match outcome {
                CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                    tracing::debug!("the daemon did not answer a read of the sign-ins in time");
                }
                CommandOutcome::Answered(_) => tracing::debug!("the sign-ins read again"),
                CommandOutcome::Error(e) => {
                    tracing::debug!(error = %e.logged(), "cannot read the sign-ins again");
                }
            },
        );
    }

    fn check_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() || !self.connected(cx) {
            return;
        }
        let started = link_command(self.connection.read(cx), |commands| {
            commands.check_sign_ins(None)
        });
        self.error = None;
        let (command, timeout) = match started {
            Ok(started) => started,
            Err(line) => {
                self.error = Some(line);
                cx.notify();
                return;
            }
        };
        tracing::debug!("checking every sign-in");
        self.slot.spawn_in(
            |this| &mut this.slot,
            SectionBusy::CheckAll,
            timeout,
            command,
            window,
            cx,
            |this, _, outcome, _, cx| this.ended(outcome, Asked::CheckAll, cx),
        );
    }

    /// A command of the section ended: what it left under Check all.
    fn ended(&mut self, outcome: CommandOutcome<()>, asked: Asked, cx: &mut Context<Self>) {
        if let Heard::Said(line) = heard(outcome, asked) {
            self.error = Some(line);
        }
        cx.notify();
    }

    fn set_interval(&mut self, mins: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() || !self.connected(cx) {
            return;
        }
        let started = link_command(self.connection.read(cx), |commands| {
            commands.set_sign_in_interval(mins)
        });
        self.error = None;
        let (command, timeout) = match started {
            Ok(started) => started,
            Err(line) => {
                self.error = Some(line);
                cx.notify();
                return;
            }
        };
        tracing::debug!("setting how often the sign-ins are checked");
        self.slot.spawn_in(
            |this| &mut this.slot,
            SectionBusy::Interval,
            timeout,
            command,
            window,
            cx,
            |this, _, outcome, _, cx| this.ended(outcome, Asked::Interval, cx),
        );
    }

    /// The runtime this section is about, as its first line says it.
    fn runtime_line(&self, cx: &App) -> String {
        let meta = self.meta.read(cx);
        let name = meta
            .shown_runtime()
            .map_or_else(|| THIS_COMPUTER.to_owned(), runtime_shown_name);
        shown_runtime_line(&name)
    }
}

impl Render for SignInsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.appearance.read(cx).native_theme(), cx);
        let connected = self.connected(cx);
        let overview = self.sign_ins.read(cx).sign_ins();
        let known = overview.is_some();
        let current = overview.map(|overview| overview.interval_mins);
        let busy = self.slot.key().copied();
        let weak = cx.weak_entity();
        let body = if connected && known {
            self.rows.clone().into_any_element()
        } else {
            line(
                SIGN_INS_UNKNOWN_ID,
                if connected {
                    SIGN_INS_NOT_SAID_TEXT
                } else {
                    NOT_CONNECTED_TEXT
                },
                &paint,
            )
            .into_any_element()
        };
        let checking_all = busy == Some(SectionBusy::CheckAll);
        let interval_text = current.map_or_else(|| UNAVAILABLE_LABEL.to_owned(), interval_label);
        v_flex()
            .w_full()
            .gap_3()
            .child(line(SIGN_INS_RUNTIME_ID, self.runtime_line(cx), &paint))
            .child(line(SIGN_INS_INTRO_ID, SIGN_INS_INTRO, &paint))
            .child(
                v_flex()
                    .w_full()
                    .gap_1p5()
                    .child(
                        Label::new(CHECK_EVERY_LABEL)
                            .id(SIGN_INS_CHECK_EVERY_ID)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(paint.muted_foreground),
                    )
                    .child(
                        div().child(dropdown_menu(
                            Button::new(SIGN_INS_INTERVAL_ID)
                                .label(interval_text)
                                .outline()
                                .small()
                                .dropdown_caret(true)
                                .loading(busy == Some(SectionBusy::Interval))
                                .disabled(busy.is_some() || !connected),
                            move |menu, _, _| interval_menu(menu, current, &weak),
                        )),
                    )
                    .child(line(SIGN_INS_INTERVAL_NOTE_ID, INTERVAL_NOTE, &paint)),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        div().child(
                            Button::new(SIGN_INS_CHECK_ALL_ID)
                                .label(if checking_all {
                                    CHECKING_LABEL
                                } else {
                                    CHECK_ALL_LABEL
                                })
                                .outline()
                                .small()
                                .loading(checking_all)
                                .disabled(busy.is_some() || !connected)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.check_all(window, cx)),
                                ),
                        ),
                    )
                    .when_some(self.error.clone(), |this, line| {
                        let color = if line.goes_on() {
                            paint.muted_foreground
                        } else {
                            paint.destructive
                        };
                        let text = line.text().to_owned();
                        this.child(
                            div()
                                .id(SIGN_INS_CHECK_ERROR_ID)
                                .role(Role::Status)
                                .test_support()
                                .aria_label(text.clone())
                                .text_xs()
                                .text_color(color)
                                .child(text),
                        )
                    }),
            )
            .child(body)
    }
}

fn line(
    id: &'static str,
    text: impl Into<gpui_kit::SharedString>,
    paint: &Paint,
) -> impl IntoElement {
    Label::new(text)
        .id(id)
        .text_xs()
        .text_color(paint.muted_foreground)
}

/// The Check every menu: each choice of the daemon, then Only when asked.
fn interval_menu(
    mut menu: PopupMenu,
    current: Option<Option<u32>>,
    section: &WeakEntity<SignInsSection>,
) -> PopupMenu {
    let choices = INTERVAL_CHOICES.map(Some).into_iter().chain([None]);
    for choice in choices {
        let section = section.clone();
        menu = menu.item(
            menu_entry(interval_item_id(choice), interval_label(choice))
                .checked(current == Some(choice))
                .on_click(move |_, window, cx| {
                    let _ = section.update(cx, |this, cx| this.set_interval(choice, window, cx));
                }),
        );
    }
    menu
}
