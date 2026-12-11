//! The Intents view in the right dock. It shares the dock with Settings and
//! is drawn only while the rail has it selected
//! ([`ShellState::right_entry`]).
//!
//! The pane shows one [`Screen`] at a time: the list ([`list`]), the create
//! screen ([`create`]) or an intent's detail ([`detail`], with its review
//! sections in [`sections`] and its actions in [`actions`]). The filter, the
//! create screen's text and which detail sections are open live in the pane,
//! so they reset when the app restarts.
//!
//! Every daemon command goes through [`IntentsPane::run`]: one at a time, so
//! while one is in flight the others do nothing. Nothing changes on screen
//! until the daemon's answer or event reaches the model. A command the daemon
//! does not answer within the shell's command timeout, or that is still
//! waiting when the connection drops, is given up with "The daemon did not
//! answer". A failed command shows the screen's one error line, a status
//! ([`INTENT_ERROR_ID`]); opening a screen or running the next command
//! clears it. Leaving a screen does not give up its command, which the
//! daemon may already be acting on: it runs to its end and frees the
//! controls, but its failure shows only on the screen it was sent from. A
//! detail whose intent the model no longer has (a reload after a reconnect)
//! goes back to the list. The list is redrawn every minute so its ages
//! advance.
//!
//! The pane paints its whole area from `Region::RightPane` (`card`,
//! `card-foreground`), like Settings; everything else comes from tokens and
//! the agent accents.

mod actions;
mod create;
mod detail;
mod list;
mod sections;

pub use actions::{
    IMPLEMENT_CANCEL_ID, IMPLEMENT_CONFIRM_ID, IMPLEMENT_DESCRIPTION_ID, IMPLEMENT_ID,
    IMPLEMENT_TITLE_ID, NOT_DONE_ID, OPEN_CHAT_ID, OPEN_PR_CANCEL_ID, OPEN_PR_CONFIRM_ID,
    OPEN_PR_DESCRIPTION_ID, OPEN_PR_ID, OPEN_PR_TITLE_ID, PR_COPY_ID, PR_URL_ID, QUEUED_REASON_ID,
    RESOLVE_CANCEL_ID, RESOLVE_CONFIRM_ID, RESOLVE_DESCRIPTION, RESOLVE_DESCRIPTION_ID, RESOLVE_ID,
    RESOLVE_IN_FOLDER_DESCRIPTION, RESOLVE_TITLE_ID, SEND_ID, START_ERROR_ID,
    START_ERROR_SECRETS_ID,
};
pub use create::{
    create_repo_item_id, kind_row_id, ChooseBug, ChooseEnhancement, ChooseMaintenance,
    ChooseNewFeature, ChooseRefactor, CREATE_CLOSE_ID, CREATE_INPUT_ID, CREATE_KEY_CONTEXT,
    CREATE_REPO_ID, CREATE_SCREEN_ID, CREATE_TITLE_ID, KIND_DESCRIPTION_ID, KIND_SHORTCUT_ID,
    KIND_TITLE_ID,
};
pub use detail::{
    kind_item_id, DETAIL_BACK_ID, DETAIL_BODY_ID, DETAIL_KIND_ID, DETAIL_SCROLL_ID, DETAIL_SLUG_ID,
    DETAIL_STATE_ID, DETAIL_TITLE_ID, DETAIL_TITLE_INPUT_ID, POLISHING_ID, POLISH_FAILED_ID,
    POLISH_SECRETS_ID, RETRY_ID,
};
pub use sections::{
    item_card_id, item_confirm_id, item_edit_id, item_input_id, item_skip_id, question_card_id,
    question_option_id, question_skip_id, section_counter_id, section_header_id, section_status_id,
    skipped_line_id, ITEM_FIXED_ID, ITEM_TEXT_ID, QUESTION_ANSWER_ID,
};

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::v_flex;
use gpui_kit::{
    div, AnyElement, App, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window,
};
use smithagents_client::ClientError;
use smithagents_core::ids::{IntentId, ItemId, QuestionId, RepoId};
use smithagents_core::intent::{AnswerInput, Intent, IntentKind, ReviewAction};
use smithagents_theme::native::NativeTheme;

use crate::feedback::state::SUBMIT_TIMEOUT;
use crate::intent_vm::{
    header_editable, idea_action_error_text, intent_error_text, IntentFilterChoice, SectionKind,
};
use crate::link::{IntentAnswer, IntentCommands, LinkError};
use crate::shell::INTENTS_PANEL;
use crate::shell_state::{ConnectionEvent, RightView, ShellServices};
use crate::sign_ins_vm::sign_in_holds;
use crate::theme_adapter::{agent_accent, region_paint, region_token_paint, srgb_to_hsla, Region};
use crate::view_models::{DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::rail::RailEntry;
use smithagents_core::agent::AgentProgram;
use smithagents_core::sign_ins::SignInHoldReason;

/// Key context of the pane, for its key bindings.
pub const KEY_CONTEXT: &str = "IntentsPane";
/// Element id of the list's heading.
pub const INTENTS_TITLE_ID: &str = "intents-title";
/// Element id of the filter button (it opens the filter menu).
pub const INTENTS_FILTER_ID: &str = "intents-filter";
/// Element id of the New intent button.
pub const INTENTS_NEW_ID: &str = "intents-new";
/// Element id of the list of cards.
pub const INTENT_LIST_ID: &str = "intent-list";
/// Element id of what the list says instead of cards.
pub const INTENTS_EMPTY_ID: &str = "intents-empty";
/// Element id of the screen's one error line (a status).
pub const INTENT_ERROR_ID: &str = "intent-error";
/// Element ids of a card's parts, inside the card ([`intent_card_id`]).
/// [`CARD_SLUG_ID`] is also the other intent's slug in a Depends on card
/// ([`item_card_id`]).
pub const CARD_DOT_ID: &str = "dot";
pub const CARD_ACCENT_ID: &str = "accent";
pub const CARD_SLUG_ID: &str = "slug";
pub const CARD_TITLE_ID: &str = "title";
pub const CARD_META_ID: &str = "meta";
pub const CARD_HEADING_ID: &str = "heading";
pub const CARD_LINE_ID: &str = "line";
const TITLE: &str = "Intents";

/// How often the list is redrawn, so its ages ("5m") advance.
const AGE_REFRESH: Duration = Duration::from_secs(60);

/// Element id of an intent's card.
pub fn intent_card_id(id: IntentId) -> ElementId {
    ElementId::Name(format!("intent-card-{id}").into())
}

/// Element id of the filter menu's entry for `choice`.
pub fn filter_item_id(choice: IntentFilterChoice) -> ElementId {
    ElementId::Name(format!("intents-filter-{}", choice.as_str()).into())
}

/// Registers the pane's key bindings: the create screen's ⌥ keys and Escape
/// ([`create`]). The list needs none: Enter and Space activate the focused
/// card (a GPUI keyboard click).
pub fn init(cx: &mut App) {
    cx.bind_keys(create::key_bindings());
}

/// What the pane shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    List,
    Create,
    Detail(IntentId),
}

/// Which command is in flight: the control that sent it shows the spinner.
/// Public, like [`IntentsPane::busy`] and [`IntentsPane::run`], for the
/// headless tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Busy {
    Create,
    Title,
    Kind,
    Retry,
    Question(QuestionId),
    Item(ItemId),
    Send,
    Resolve,
    /// An idea intent's "Open pull request".
    PullRequest,
    /// An idea intent's "Create implementation intent".
    Implementation,
}

pub struct IntentsPane {
    services: ShellServices,
    focus: FocusHandle,
    screen: Screen,
    /// The detail's intent was in the model since the detail opened: if it
    /// leaves (a reload without it), the pane goes back to the list. One
    /// just created may arrive after its detail opens.
    detail_seen: bool,
    filter: IntentFilterChoice,
    /// The screen's error line.
    error: Option<String>,
    /// A refused Send: the error line it set and the daemon's own message,
    /// which the daemon also records as the intent's start error. The detail
    /// then leaves the error line out ([`IntentsPane::error_line_repeats_start_error`]).
    send_refusal: Option<(String, String)>,
    /// The command in flight, and the screen it was sent from.
    command_slot: CommandSlot<(Busy, Option<Screen>)>,
    /// One focus handle per card drawn, so each card is a tab stop.
    card_focus: HashMap<IntentId, FocusHandle>,
    /// The list's scroll position.
    scroll: ScrollHandle,
    /// The create screen's text, kept between visits.
    text_box: Entity<TextareaState>,
    /// The repository picked in the create screen's menu.
    picked_repo: Option<RepoId>,
    /// The kind of the create in flight, whose row shows the spinner.
    creating_kind: Option<IntentKind>,
    /// The detail's scroll position; a new one for each detail opened.
    detail_scroll: ScrollHandle,
    /// The detail's title as a button (a tab stop), and the input that
    /// replaces it while the title of `editing_title` is edited.
    title_focus: FocusHandle,
    title_input: Entity<InputState>,
    editing_title: Option<IntentId>,
    /// The detail's sections the user opened or closed, or answered or
    /// reviewed in (kept open); the others follow `SectionVm::starts_open`.
    section_toggles: HashMap<(IntentId, SectionKind), bool>,
    /// The answer of the `Busy::Question` in flight, whose button shows the
    /// spinner.
    pressed_answer: Option<AnswerInput>,
    /// The input that edits an item's text, and the item it edits while it
    /// is open (one item at a time).
    item_input: Entity<InputState>,
    item_edit: Option<sections::ItemEdit>,
    /// The focus of the Edit button of the item edited last
    /// (`item_edit_return`), where closing the input puts a keyboard user.
    item_edit_focus: FocusHandle,
    item_edit_return: Option<ItemId>,
    /// The action of the `Busy::Item` in flight, whose button shows the
    /// spinner.
    pressed_review: Option<ReviewAction>,
    _age_refresh: Task<()>,
    /// The programs held for their sign-in as the pane last drew them: it
    /// wakes on a change of the sign-ins only when these change.
    sign_in_holds: Vec<(AgentProgram, SignInHoldReason)>,
    _subscriptions: Vec<Subscription>,
}

impl IntentsPane {
    pub fn new(services: ShellServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let held_now = sign_in_holds(services.sign_ins.read(cx).sign_ins());
        let text_box = create::new_text_box(window, cx);
        let title_input = detail::new_title_input(window, cx);
        let item_input = sections::new_item_input(window, cx);
        let subscriptions = vec![
            cx.observe_in(&services.intents, window, |this, _, window, cx| {
                this.on_intents_changed(window, cx);
            }),
            cx.observe(&services.agents, |_, _, cx| cx.notify()),
            // Only a change of which programs are held for their sign-in
            // is the pane's: the rest of the overview is not.
            cx.observe(&services.sign_ins, |this, state, cx| {
                let holds = sign_in_holds(state.read(cx).sign_ins());
                if holds != this.sign_in_holds {
                    this.sign_in_holds = holds;
                    cx.notify();
                }
            }),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.chrome, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Dropped) {
                        tracing::warn!(
                            busy = ?this.busy(),
                            "the connection dropped while an intent command waited"
                        );
                        this.command_slot.give_up();
                        cx.notify();
                    }
                },
            ),
            // The kind rows follow whether the text is blank.
            cx.subscribe_in(&text_box, window, |_, _, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &title_input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.save_title(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &item_input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.save_item_edit(window, cx);
                    }
                },
            ),
            // The shell focuses the pane when it shows it: on the create
            // screen the text box takes that focus, as when the screen opens.
            cx.on_focus(&focus, window, |this, window, cx| {
                if this.screen == Screen::Create {
                    this.text_box
                        .update(cx, |text_box, cx| text_box.focus(window, cx));
                }
            }),
        ];
        Self {
            services,
            focus,
            screen: Screen::List,
            detail_seen: false,
            filter: IntentFilterChoice::default(),
            error: None,
            send_refusal: None,
            command_slot: CommandSlot::new(),
            card_focus: HashMap::new(),
            scroll: ScrollHandle::new(),
            text_box,
            picked_repo: None,
            creating_kind: None,
            detail_scroll: ScrollHandle::new(),
            title_focus: cx.focus_handle().tab_stop(true),
            title_input,
            editing_title: None,
            section_toggles: HashMap::new(),
            pressed_answer: None,
            item_input,
            item_edit: None,
            item_edit_focus: cx.focus_handle().tab_stop(true),
            item_edit_return: None,
            pressed_review: None,
            _age_refresh: refresh_ages(cx),
            sign_in_holds: held_now,
            _subscriptions: subscriptions,
        }
    }

    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    pub fn filter(&self) -> IntentFilterChoice {
        self.filter
    }

    /// The command in flight, if any.
    pub fn busy(&self) -> Option<Busy> {
        self.command_slot.key().map(|(key, _)| *key)
    }

    /// Shows `screen` and clears the error line. The create screen's text box
    /// takes the focus. Otherwise a keyboard user stays in the pane: back on
    /// the list the focus goes to the card the detail was opened from,
    /// elsewhere to the pane.
    pub(crate) fn open_screen(
        &mut self,
        screen: Screen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(?screen, "intents screen");
        let previous = std::mem::replace(&mut self.screen, screen);
        self.error = None;
        self.send_refusal = None;
        self.editing_title = None;
        self.item_edit = None;
        self.detail_seen = match screen {
            Screen::Detail(id) => self.services.intents.read(cx).intent(id).is_some(),
            Screen::List | Screen::Create => false,
        };
        if screen != previous && matches!(screen, Screen::Detail(_)) {
            self.detail_scroll = ScrollHandle::new();
        }
        if screen == Screen::Create {
            self.text_box
                .update(cx, |text_box, cx| text_box.focus(window, cx));
        } else if self.focus.contains_focused(window, cx) {
            let card = match (previous, screen) {
                (Screen::Detail(id), Screen::List) => self.card_focus.get(&id),
                _ => None,
            };
            card.unwrap_or(&self.focus).focus(window, cx);
        }
        cx.notify();
    }

    /// Sends one command. Does nothing while another is in flight: `command`
    /// is dropped unpolled, so it is never sent. Clears the error line, marks
    /// `key` busy and waits for the answer at most the shell's command
    /// timeout (an idea action, which may push and run `gh` for minutes, as
    /// long as a submission: [`SUBMIT_TIMEOUT`]); then clears busy and
    /// either calls `done` with the answer or sets the error line
    /// (`intent_error_text`, the daemon's own sentence for an idea action's
    /// `invalid_state`, or "The daemon did not
    /// answer" on a timeout) if the pane still shows the screen the command
    /// was sent from. Opening another screen meanwhile does not give the
    /// command up. The model learns of the answer from the link, not from
    /// here.
    pub fn run(
        &mut self,
        key: Busy,
        command: IntentAnswer,
        done: impl FnOnce(&mut Self, Intent, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(busy) = self.busy() {
            tracing::debug!(?key, ?busy, "an intent command is already in flight");
            return;
        }
        tracing::debug!(?key, "sending an intent command");
        self.error = None;
        self.send_refusal = None;
        let timeout = match key {
            Busy::PullRequest | Busy::Implementation => SUBMIT_TIMEOUT,
            _ => self.services.connection.read(cx).command_timeout(),
        };
        let sent_from = Some(self.screen);
        self.command_slot.spawn_in(
            |this| &mut this.command_slot,
            (key, sent_from),
            timeout,
            command,
            window,
            cx,
            move |this, (key, sent_from), outcome, window, cx| {
                this.finish(key, sent_from, outcome, done, window, cx);
            },
        );
    }

    fn finish(
        &mut self,
        key: Busy,
        sent_from: Option<Screen>,
        outcome: CommandOutcome<Intent>,
        done: impl FnOnce(&mut Self, Intent, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!(?key, "the daemon did not answer an intent command in time");
                self.show_failure(sent_from, DAEMON_SILENT_TEXT.to_owned());
            }
            CommandOutcome::Answered(intent) => {
                tracing::debug!(?key, intent = %intent.id, "intent command answered");
                done(self, intent, window, cx);
            }
            CommandOutcome::Error(e) => {
                // Never `{e}`: the daemon's message can name a variable.
                tracing::warn!(?key, "intent command failed: {}", e.logged());
                let text = match key {
                    Busy::PullRequest | Busy::Implementation => idea_action_error_text(&e),
                    _ => intent_error_text(&e),
                };
                if let (Busy::Send, LinkError::Client(ClientError::Api { message, .. })) = (key, &e)
                {
                    self.send_refusal = Some((text.clone(), message.clone()));
                }
                self.show_failure(sent_from, text);
            }
        }
        cx.notify();
    }

    /// Sends the command `make` builds through [`Self::run`]. While another
    /// command is in flight it does nothing (`make` is not called, so nothing
    /// is sent); without a link the error line says so.
    fn command(
        &mut self,
        key: Busy,
        make: impl FnOnce(&dyn IntentCommands) -> IntentAnswer,
        done: impl FnOnce(&mut Self, Intent, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(busy) = self.busy() {
            tracing::debug!(?key, ?busy, "an intent command is already in flight");
            return;
        }
        let Some(command) = self
            .services
            .connection
            .read(cx)
            .intent_commands()
            .map(make)
        else {
            self.error = Some(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        self.run(key, command, done, window, cx);
    }

    /// Puts a command's failure on the error line if the pane still shows
    /// `sent_from`, the screen the command was sent from; a failure never
    /// lands on another screen.
    fn show_failure(&mut self, sent_from: Option<Screen>, text: String) {
        if sent_from == Some(self.screen) {
            self.error = Some(text);
        } else {
            tracing::debug!(
                ?sent_from,
                screen = ?self.screen,
                "a command failed after its screen was left"
            );
        }
    }

    fn on_intents_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (detail_present, title_editable) = {
            let intents = self.services.intents.read(cx);
            let present = match self.screen {
                Screen::Detail(id) => Some(intents.intent(id).is_some()),
                Screen::List | Screen::Create => None,
            };
            let editable = self
                .editing_title
                .map(|id| intents.intent(id).is_some_and(header_editable));
            (present, editable)
        };
        // The intent is being polished, or was sent, while its title input
        // was open: the input goes, and a keyboard user stays in the pane.
        if title_editable == Some(false) {
            self.editing_title = None;
            if self.title_input.focus_handle(cx).is_focused(window) {
                self.focus.focus(window, cx);
            }
        }
        // Likewise the item input, once its item cannot be reviewed.
        self.close_stale_item_edit(window, cx);
        match detail_present {
            Some(true) => self.detail_seen = true,
            Some(false) if self.detail_seen => {
                tracing::debug!("the open intent is gone; back to the list");
                self.open_screen(Screen::List, window, cx);
            }
            _ => {}
        }
        // The dock draws the pane from a cache: the model and the theme reach
        // it through narrow state entities.
        cx.notify();
    }

    /// The screen's error line, a status that announces itself, if a command
    /// failed.
    pub(crate) fn error_line(&self, paint: &Paint) -> Option<AnyElement> {
        let text = self.error.clone()?;
        Some(
            div()
                .id(INTENT_ERROR_ID)
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .flex_none()
                .px_3()
                .pb_2()
                .text_xs()
                .text_color(paint.destructive)
                .child(text)
                .into_any_element(),
        )
    }
}

/// Redraws the pane every [`AGE_REFRESH`] while it exists.
fn refresh_ages(cx: &mut Context<IntentsPane>) -> Task<()> {
    cx.spawn(async move |pane, cx| loop {
        cx.background_executor().timer(AGE_REFRESH).await;
        if pane.update(cx, |_, cx| cx.notify()).is_err() {
            break;
        }
    })
}

impl BasePanel for IntentsPane {
    fn panel_name(&self) -> &'static str {
        INTENTS_PANEL
    }

    /// Drawn only while the rail has Intents selected, so the dock's group
    /// has one visible panel and draws no tab bar.
    fn visible(&self, cx: &App) -> bool {
        self.services.chrome.read(cx).right_view(cx) == RightView::Entry(RailEntry::Intents)
    }

    /// The dock is locked to the shell's layout; its panels never close.
    fn closable(&self, _: &App) -> bool {
        false
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for IntentsPane {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(TITLE.into())
    }

    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        TITLE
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

impl EventEmitter<PanelEvent> for IntentsPane {}

impl Focusable for IntentsPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for IntentsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.services.appearance.read(cx).shared_native_theme(), cx);
        let content = match self.screen {
            Screen::List => self.list_screen(&paint, cx).into_any_element(),
            Screen::Create => self.create_screen(&paint, cx).into_any_element(),
            Screen::Detail(id) => self.detail_screen(id, &paint, cx),
        };
        v_flex()
            .id(INTENTS_PANEL)
            .test_support()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .size_full()
            .bg(paint.surface)
            .text_color(paint.foreground)
            .child(content)
    }
}

/// The colors one frame of the pane paints with, all from the theme.
pub(crate) struct Paint {
    /// Shared with the state: no copy of the theme per frame.
    native: Option<Rc<NativeTheme>>,
    surface: Hsla,
    foreground: Hsla,
    muted_foreground: Hsla,
    /// The error line.
    destructive: Hsla,
    /// A card's outline, and its bar without an agent.
    border: Hsla,
    /// A card under the pointer.
    hover: Hsla,
    /// The keyboard focus ring.
    ring: Hsla,
}

impl Paint {
    fn new(native: Option<Rc<NativeTheme>>, cx: &App) -> Self {
        let (surface, foreground) = region_paint(native.as_deref(), Region::RightPane, cx);
        let token = |name: &str| region_token_paint(native.as_deref(), Region::RightPane, name, cx);
        Self {
            surface,
            foreground,
            muted_foreground: token("muted-foreground"),
            destructive: token("destructive"),
            border: token("border"),
            hover: token("muted"),
            ring: token("ring"),
            native,
        }
    }

    /// A token's color as the pane reads it, through
    /// [`region_token_paint`] (a status dot's `status-ok`, `status-warn` and
    /// so on; an idle dot's `muted-foreground` is the pane's muted text
    /// part).
    pub(crate) fn token(&self, token: &str, cx: &App) -> Hsla {
        region_token_paint(self.native.as_deref(), Region::RightPane, token, cx)
    }

    /// The agent color for `hue`; `None` only without a native theme.
    fn accent(&self, hue: f32) -> Option<Hsla> {
        self.native
            .as_deref()
            .map(|native| srgb_to_hsla(agent_accent(native, hue)))
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui_kit::TestAppContext;
    use smithagents_theme::color::Srgb;
    use smithagents_theme::regions::Part;
    use smithagents_theme::tokens::ThemeSet;

    use super::Paint;
    use crate::theme_adapter::srgb_to_hsla;

    #[gpui_kit::test]
    fn the_panes_token_reads_follow_their_parts(cx: &mut TestAppContext) {
        let mut native = ThemeSet::embedded().native("smith-dark").unwrap().unwrap();
        // A muted text, border and accent of their own, none of them a
        // token's.
        let muted = Srgb { r: 1, g: 2, b: 3 };
        let border = Srgb { r: 4, g: 5, b: 6 };
        let accent = Srgb { r: 7, g: 8, b: 9 };
        for color in [muted, border, accent] {
            assert!(!native.colors.values().any(|token| *token == color));
        }
        native.regions.set(Part::SidebarMutedText, muted);
        native.regions.set(Part::FrameBorder, border);
        native.regions.set(Part::Accent, accent);
        let status_ok = srgb_to_hsla(native.colors["status-ok"]);
        cx.update(|cx| {
            let paint = Paint::new(Some(Rc::new(native)), cx);
            assert_eq!(
                paint.token("muted-foreground", cx),
                srgb_to_hsla(muted),
                "an idle dot"
            );
            assert_eq!(paint.token("border", cx), srgb_to_hsla(border));
            assert_eq!(paint.token("primary", cx), srgb_to_hsla(accent));
            assert_eq!(
                paint.token("status-ok", cx),
                status_ok,
                "a token with no part"
            );
            assert_eq!(paint.muted_foreground, srgb_to_hsla(muted));
            assert_eq!(paint.border, srgb_to_hsla(border));
        });
    }
}
