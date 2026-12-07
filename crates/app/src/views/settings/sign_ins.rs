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
use crate::model::Connection;
use crate::secrets_vm::{secret_error_text, CHECKING_LABEL};
use crate::shell_state::{
    AppearanceState, ChromeState, ConnectionEvent, ConnectionState, RightView, ShellServices,
    SignInsState, WorkspaceMeta,
};
use crate::sign_ins_vm::{ASSIGN_GOES_ON_TEXT, CHECK_ALL_LABEL, SIGN_INS_NOT_SAID_TEXT};
use crate::view_models::{SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::overlay::dropdown_menu;
use crate::views::rail::RailEntry;
use crate::views::sign_ins::{SignInPlace, SignInRows};
use crate::workspace_vm::{runtime_shown_name, shown_runtime_line, THIS_COMPUTER};

pub const SIGN_INS_RUNTIME_ID: &str = "sign-ins-runtime";
pub const SIGN_INS_INTRO_ID: &str = "sign-ins-intro";
pub const SIGN_INS_UNKNOWN_ID: &str = "sign-ins-unknown";
pub const SIGN_INS_INTERVAL_ID: &str = "sign-ins-interval";
pub const SIGN_INS_INTERVAL_NOTE_ID: &str = "sign-ins-interval-note";
pub const SIGN_INS_CHECK_ALL_ID: &str = "sign-ins-check-all";
pub const SIGN_INS_CHECK_ERROR_ID: &str = "sign-ins-check-error";
pub const AGENTS_GROUP_ID: &str = "sign-ins-agents";
pub const OTHERS_GROUP_ID: &str = "sign-ins-others";
pub const NO_PLUGIN_SIGN_INS_ID: &str = "sign-ins-no-plugin";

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

pub struct SignInsSection {
    appearance: Entity<AppearanceState>,
    sign_ins: Entity<SignInsState>,
    chrome: Entity<ChromeState>,
    connection: Entity<ConnectionState>,
    meta: Entity<WorkspaceMeta>,
    rows: Entity<SignInRows>,
    slot: CommandSlot<SectionBusy>,
    refresh_slot: CommandSlot<()>,
    in_view: bool,
    error: Option<String>,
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
            cx.observe(&sign_ins, |_, _, cx| cx.notify()),
            cx.observe_in(&chrome, window, |this, _, window, cx| {
                this.notice_in_view(window, cx);
            }),
            cx.observe(&connection, |_, _, cx| cx.notify()),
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
        ];
        Self {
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
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            (
                conn.sign_in_commands()
                    .map(|commands| commands.check_sign_ins(None)),
                conn.command_timeout(),
            )
        };
        self.error = None;
        let Some(command) = command else {
            self.error = Some(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        tracing::debug!("checking every sign-in");
        self.slot.spawn_in(
            |this| &mut this.slot,
            SectionBusy::CheckAll,
            timeout,
            command,
            window,
            cx,
            |this, _, outcome, _, cx| {
                match outcome {
                    CommandOutcome::Answered(()) => tracing::debug!("every sign-in is checked"),
                    CommandOutcome::Error(e) => {
                        tracing::warn!("a sign-in command failed: check all {}", e.logged());
                        this.error = Some(secret_error_text(&e));
                    }
                    CommandOutcome::TimedOut => {
                        tracing::debug!("the daemon is still checking every sign-in");
                        this.error = Some(ASSIGN_GOES_ON_TEXT.to_owned());
                    }
                    CommandOutcome::Disconnected => {
                        tracing::warn!("the connection dropped while a check of all waited");
                        this.error = Some(DAEMON_SILENT_TEXT.to_owned());
                    }
                }
                cx.notify();
            },
        );
    }

    fn set_interval(&mut self, mins: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        if self.slot.is_busy() || !self.connected(cx) {
            return;
        }
        let (command, timeout) = {
            let conn = self.connection.read(cx);
            (
                conn.sign_in_commands()
                    .map(|commands| commands.set_sign_in_interval(mins)),
                conn.command_timeout(),
            )
        };
        self.error = None;
        let Some(command) = command else {
            self.error = Some(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        tracing::debug!("setting how often the sign-ins are checked");
        self.slot.spawn_in(
            |this| &mut this.slot,
            SectionBusy::Interval,
            timeout,
            command,
            window,
            cx,
            |this, _, outcome, _, cx| {
                match outcome {
                    CommandOutcome::Answered(()) => tracing::debug!("the interval is set"),
                    CommandOutcome::Error(e) => {
                        tracing::warn!("a sign-in command failed: interval {}", e.logged());
                        this.error = Some(secret_error_text(&e));
                    }
                    CommandOutcome::TimedOut => {
                        tracing::warn!("the daemon did not answer a change of the interval");
                        this.error = Some(DAEMON_SILENT_TEXT.to_owned());
                    }
                    CommandOutcome::Disconnected => {
                        tracing::warn!("the connection dropped while an interval change waited");
                        this.error = Some(DAEMON_SILENT_TEXT.to_owned());
                    }
                }
                cx.notify();
            },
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
                    .when_some(self.error.clone(), |this, text| {
                        let color = if text == ASSIGN_GOES_ON_TEXT {
                            paint.muted_foreground
                        } else {
                            paint.destructive
                        };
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
