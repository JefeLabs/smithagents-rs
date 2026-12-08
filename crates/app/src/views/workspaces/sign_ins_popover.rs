//! The popover the card's Sign-ins button opens ([`SignInsPopover`]): the
//! title, which runtime it is about, the shown runtime's sign-ins as one list
//! ([`SignInRows`] in its popover place), Check all and Settings…. The card
//! owns when it shows ([`WorkspaceCard`]); this entity draws what it holds
//! and sends Check all.
//!
//! Before the daemon has said what it is signed in to, and while the
//! connection is down, it says so in place of the rows
//! ([`SIGN_INS_NOT_SAID_TEXT`], [`NOT_CONNECTED_TEXT`]) and its buttons are
//! disabled. A press outside it closes it, except on the button that opened
//! it, which closes it itself.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _, ThemeStyled as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, AppContext as _, Bounds, Context, ElementId, Entity, FocusHandle,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseDownEvent, ParentElement as _,
    Pixels, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, WeakEntity, Window,
};

use super::card::WorkspaceCard;
use crate::model::Connection;
use crate::secrets_vm::CHECKING_LABEL;
use crate::shell_state::{
    AppearanceState, ChromeState, ConnectionEvent, ConnectionState, ShellServices, SignInsState,
    WorkspaceMeta,
};
use crate::sign_ins_vm::{CHECK_ALL_LABEL, SETTINGS_LABEL, SIGN_INS_NOT_SAID_TEXT, SIGN_INS_TITLE};
use crate::theme_adapter::token_paint;
use crate::view_models::{SettingsSection, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::sign_ins::{
    heard, link_command, Asked, ErrorLine, Heard, SignInPlace, SignInRows,
};
use crate::workspace_vm::{runtime_shown_name, shown_runtime_line, THIS_COMPUTER};

/// Element id of the popover.
pub const SIGN_INS_POPOVER_ID: &str = "sign-ins-popover";
/// Element id of its second line, which says which runtime it is about.
pub const SIGN_INS_POPOVER_RUNTIME_ID: &str = "sign-ins-popover-runtime";
/// Element id of the line that stands in for the rows.
pub const SIGN_INS_POPOVER_UNKNOWN_ID: &str = "sign-ins-popover-unknown";
/// Element id of its Check all.
pub const SIGN_INS_POPOVER_CHECK_ALL_ID: &str = "sign-ins-popover-check-all";
/// Element id of its Settings….
pub const SIGN_INS_POPOVER_SETTINGS_ID: &str = "sign-ins-popover-settings";
/// Element id of the line under Check all when it failed or goes on.
pub const SIGN_INS_POPOVER_ERROR_ID: &str = "sign-ins-popover-error";
const TITLE_ID: &str = "sign-ins-popover-title";

/// The popover's width; it scrolls beyond the room the card gives it
/// ([`SignInsPopover::new`]).
const WIDTH: f32 = 380.;

/// What the popover draws, and Check all.
pub struct SignInsPopover {
    card: WeakEntity<WorkspaceCard>,
    appearance: Entity<AppearanceState>,
    sign_ins: Entity<SignInsState>,
    connection: Entity<ConnectionState>,
    meta: Entity<WorkspaceMeta>,
    chrome: Entity<ChromeState>,
    rows: Entity<SignInRows>,
    check_all: CommandSlot<()>,
    error: Option<ErrorLine>,
    /// The keyboard's focus while the popover is open.
    focus: FocusHandle,
    /// Where the last frame drew the card's Sign-ins button.
    button: Rc<Cell<Bounds<Pixels>>>,
    /// The height the card gives the popover, down to the window's edge.
    room: Rc<Cell<Pixels>>,
    _subscriptions: Vec<Subscription>,
}

impl SignInsPopover {
    /// The popover of `card`, whose button was last drawn at `button` and
    /// which the card gives `room` of height.
    pub fn new(
        card: WeakEntity<WorkspaceCard>,
        services: ShellServices,
        button: Rc<Cell<Bounds<Pixels>>>,
        room: Rc<Cell<Pixels>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = {
            let services = services.clone();
            cx.new(|cx| SignInRows::new(SignInPlace::Popover, services, cx))
        };
        let ShellServices {
            appearance,
            sign_ins,
            connection,
            meta,
            chrome,
            ..
        } = services;
        let subscriptions = vec![
            cx.observe(&appearance, |_, _, cx| cx.notify()),
            cx.observe(&meta, |_, _, cx| cx.notify()),
            cx.observe(&connection, |_, _, cx| cx.notify()),
            cx.observe(&sign_ins, |this, _, cx| {
                // The rows changed: "the daemon is still working on it" has
                // been answered. A refusal stays until the next command.
                if this.error.as_ref().is_some_and(ErrorLine::goes_on) {
                    this.error = None;
                }
                cx.notify();
            }),
            cx.subscribe(&connection, |this, _, event: &ConnectionEvent, cx| {
                if matches!(event, ConnectionEvent::Dropped) {
                    this.error = None;
                    if this.check_all.give_up() {
                        tracing::warn!("the connection dropped while Check all waited");
                    }
                    cx.notify();
                }
            }),
        ];
        Self {
            card,
            appearance,
            sign_ins,
            connection,
            meta,
            chrome,
            rows,
            check_all: CommandSlot::new(),
            error: None,
            focus: cx.focus_handle(),
            button,
            room,
            _subscriptions: subscriptions,
        }
    }

    /// The handle the card gives the keyboard's focus to when it opens the
    /// popover.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The popover is about to open: no panel or question of an earlier
    /// opening stays open under a row.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.rows.update(cx, |rows, cx| rows.forget_panels(cx));
    }

    /// Escape: closes the question one of the rows asks, with the focus to
    /// its row's Sign out button. False when there is none.
    pub fn close_question(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let open = self.rows.read(cx).question_open();
        if open {
            self.rows
                .update(cx, |rows, cx| rows.close_question(window, cx));
        }
        open
    }

    fn connected(&self, cx: &gpui_kit::App) -> bool {
        self.connection.read(cx).connection() == Connection::Connected
    }

    fn check_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.check_all.is_busy() || !self.connected(cx) {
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
        self.check_all.spawn_in(
            |this| &mut this.check_all,
            (),
            timeout,
            command,
            window,
            cx,
            |this, (), outcome, _, cx| this.ended(outcome, cx),
        );
    }

    /// Check all ended: what it left under it.
    fn ended(&mut self, outcome: CommandOutcome<()>, cx: &mut Context<Self>) {
        if let Heard::Said(line) = heard(outcome, Asked::CheckAll) {
            self.error = Some(line);
        }
        cx.notify();
    }

    /// Settings…: the popover closes and Settings shows Sign-ins.
    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!("opening Settings, Sign-ins from the card's popover");
        let _ = self
            .card
            .update(cx, |card, cx| card.close_sign_ins(window, cx));
        self.chrome.update(cx, |chrome, cx| {
            chrome.request_settings_focus(SettingsSection::SignIns, cx)
        });
    }

    /// The runtime this popover is about, as its second line says it.
    fn runtime_line(&self, cx: &gpui_kit::App) -> String {
        let name = self
            .meta
            .read(cx)
            .shown_runtime()
            .map_or_else(|| THIS_COMPUTER.to_owned(), runtime_shown_name);
        shown_runtime_line(&name)
    }

    /// A press outside the popover closes it, except on the card's button.
    fn pressed_outside(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.button.get().contains(&event.position) {
            return;
        }
        let _ = self
            .card
            .update(cx, |card, cx| card.close_sign_ins(window, cx));
    }
}

impl Render for SignInsPopover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.appearance.read(cx).native_theme();
        let token = |name: &str| token_paint(native, name, cx);
        let (foreground, muted, destructive) = (
            token("popover-foreground"),
            token("muted-foreground"),
            token("destructive"),
        );
        let connected = self.connected(cx);
        let known = self.sign_ins.read(cx).sign_ins().is_some();
        let body = if connected && known {
            self.rows.clone().into_any_element()
        } else {
            let text = if connected {
                SIGN_INS_NOT_SAID_TEXT
            } else {
                NOT_CONNECTED_TEXT
            };
            line(SIGN_INS_POPOVER_UNKNOWN_ID, text, muted).into_any_element()
        };
        let checking = self.check_all.is_busy();
        let error = self.error.clone();
        v_flex()
            .id(SIGN_INS_POPOVER_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(SIGN_INS_TITLE)
            .track_focus(&self.focus)
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                this.pressed_outside(event, window, cx)
            }))
            .popover_style(cx)
            .w(px(WIDTH))
            .max_h(self.room.get())
            .overflow_y_scroll()
            .px_3()
            .py_2()
            .gap_2()
            .child(
                Label::new(SIGN_INS_TITLE)
                    .id(TITLE_ID)
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(foreground),
            )
            .child(line(
                SIGN_INS_POPOVER_RUNTIME_ID,
                self.runtime_line(cx),
                muted,
            ))
            .child(body)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(SIGN_INS_POPOVER_CHECK_ALL_ID)
                            .label(if checking {
                                CHECKING_LABEL
                            } else {
                                CHECK_ALL_LABEL
                            })
                            .outline()
                            .small()
                            .loading(checking)
                            .disabled(checking || !connected)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.check_all(window, cx)),
                            ),
                    )
                    .child(
                        Button::new(SIGN_INS_POPOVER_SETTINGS_ID)
                            .label(SETTINGS_LABEL)
                            .outline()
                            .small()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                            ),
                    ),
            )
            .when_some(error, |this, error| {
                let color = if error.goes_on() { muted } else { destructive };
                this.child(status_line(
                    SIGN_INS_POPOVER_ERROR_ID,
                    error.text().to_owned(),
                    color,
                ))
            })
    }
}

fn line(id: impl Into<ElementId>, text: impl Into<gpui_kit::SharedString>, color: Hsla) -> Label {
    Label::new(text).id(id).text_xs().text_color(color)
}

fn status_line(id: &'static str, text: String, color: Hsla) -> AnyElement {
    div()
        .id(id)
        .role(Role::Status)
        .test_support()
        .aria_label(text.clone())
        .text_xs()
        .text_color(color)
        .child(text)
        .into_any_element()
}
