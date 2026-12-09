//! The fields sheet: what a person may give one plugin's resource on the
//! shown runtime's daemon ([`open`], from `Edit fields…` in a tool view's
//! heading). A field with no role may be given one, a value of the `status`
//! field a category, and every override the daemon keeps for the plugin is
//! listed with a `Remove`, whatever its resource, beside what the daemon says
//! it does not apply now or applies in part. The sheet edits the plugin's
//! whole stored set ([`FieldsDraft`]) and `Save` replaces it.
//!
//! The first line says whose runtime this is (`Runtime: <name>`): what is
//! changed here is kept by that runtime's daemon alone.
//!
//! - **Three reads, each on its own.** The overrides, the daemon's words (the
//!   roles each field type may take, and the categories) and the values of the
//!   `status` field are asked in that order and each lands when it answers,
//!   given up on after the shell's command timeout. The overrides alone draw
//!   the list, `Remove` and `Save`, so a catalog that stalls (a plugin's
//!   command check can take seconds) delays only the menus: until it answers
//!   the line `Reading the roles and categories…` stands where they will be,
//!   and a role or category already given is drawn as text. If it fails, or
//!   passes its bound, the sheet keeps the list, `Remove` and `Save` and
//!   offers no role, category or menu. A failed overrides read draws no
//!   editor and no `Save`. The values may fail alone.
//! - **The fields are the model's when the overrides answer,** kept for the
//!   sheet's life: a read of the plugin's fields that arrives while it is open
//!   does not move its rows.
//! - **Save sends the draft whole** over the set the sheet read: the daemon
//!   sends nothing when its set is no longer that one (another app saved
//!   meanwhile), and the sheet says so and keeps `Save` off. A refusal and a
//!   silence keep the sheet and what was typed; a whole-set replace stores the
//!   same twice, so a silent save may be sent again. A save that the daemon
//!   stored but could not fully rebuild closes the sheet and is said in the
//!   status bar. The plugin's new fields come by its `plugin_updated` event.
//! - **A save that is out cannot be closed or sent again:** `Cancel` is off,
//!   Escape does nothing and the roles, categories and `Remove` buttons are
//!   off until the answer or the timeout.
//! - **Enter saves nothing and an outside click closes nothing:** what was
//!   typed is not lost to a stray key or click. Escape and `Cancel` close it.
//!
//! What a plugin, a service or a person typed is drawn through
//! [`shown_text`]: one line, cut. The log holds counts and codes only: never a
//! field's label, key or value, a plugin's or resource's name, or a message.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
};
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use smithagents_client::ClientError;
use smithagents_core::overrides::PluginVocabulary;
use smithagents_core::plugin::{FieldInfo, ValuesPage, Vocabulary};

use crate::fields_vm::{
    add_field_form, entry_rows, field_rows, fields_context, fields_title, not_rebuilt_text,
    replaces_text, saved_text, status_field, value_rows, values_caption, CategoryCell, EntryId,
    EntryRowVm, FieldRowVm, FieldsDraft, FieldsRequest, RoleCell, ValueRowVm, ADDED_MARK,
    ADD_BUTTON_LABEL, ADD_CAPTION, CANCEL_LABEL, CHANGED_TEXT, ENTRIES_CAPTION, FIELDS_CAPTION,
    GIVE_CATEGORY_LABEL, GIVE_ROLE_LABEL, IN_PART_CAPTION, NOT_APPLIED_CAPTION, NO_ENTRIES_TEXT,
    NO_ROLE_LABEL, READING_TEXT, REMOVE_LABEL, SAVE_LABEL, SAVE_SILENT_TEXT, VALUES_UNREAD_TEXT,
    WORDS_READING_TEXT,
};
use crate::filters_vm::MAX_MENU_VALUES;
use crate::link::{LinkError, VocabularySaved};
use crate::model::Connection;
use crate::shell_state::{ConnectionEvent, ShellServices};
use crate::theme_adapter::token_paint;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{
    command_error_text, StatusMessage, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT,
};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::input_form::{menu_entry, InputForm};
use crate::views::keys::without_enter;
use crate::workspace_vm::{runtime_shown_name, shown_runtime_line, THIS_COMPUTER};

/// The sheet's content, which holds the parts below.
pub const FIELDS_SHEET_ID: &str = "fields-sheet";
pub const FIELDS_SHEET_TITLE_ID: &str = "fields-sheet-title";
/// The two lines of context, one element that reads them joined by a line break.
pub const FIELDS_CONTEXT_ID: &str = "fields-sheet-context";
/// Reading, the overrides' failure, else the catalog's.
pub const FIELDS_STATE_ID: &str = "fields-sheet-state";
/// `Reading the roles and categories…`.
pub const FIELDS_WORDS_ID: &str = "fields-sheet-words";
/// The values of the `status` field could not be read.
pub const FIELDS_VALUES_NOTE_ID: &str = "fields-sheet-values-note";
pub const FIELDS_NO_ENTRIES_ID: &str = "fields-sheet-no-entries";
/// The daemon's sentences about entries it does not apply.
pub const FIELDS_NOT_APPLIED_ID: &str = "fields-sheet-not-applied";
/// The daemon's sentences about entries it applies in part.
pub const FIELDS_IN_PART_ID: &str = "fields-sheet-in-part";
pub const FIELDS_REPLACES_ID: &str = "fields-sheet-replaces";
/// A refusal, a set changed meanwhile, or silence.
pub const FIELDS_NOTE_ID: &str = "fields-sheet-note";
pub const FIELDS_SAVE_ID: &str = "fields-sheet-save";
pub const FIELDS_CANCEL_ID: &str = "fields-sheet-cancel";
/// What the dialog keeps of the window's height outside the sheet: its
/// margin above (16), its border and padding and the one-line title (the
/// sheet starts at 61) and its border and padding below (33). The sheet is at
/// most the window's height less this, read at each render, and never more
/// than the window leaves. Its body is the part that shrinks and scrolls; the
/// state line and the note above the buttons are bounded
/// ([`message_cap`]) and scroll too, so the buttons are inside the
/// dialog in a window of the smallest size the app allows.
pub const FIELDS_SHEET_CHROME: f32 = 94.;

/// How wide the sheet is.
const SHEET_WIDTH: f32 = 560.;
/// The height the state line and the note each take at most: twelve in a
/// hundred of the window's height, from a little over two lines (the smallest window, 400 high) to
/// six; the rest scrolls, and a mark says there is more.
const MESSAGE_SHARE: f32 = 0.12;
const MIN_MESSAGE_HEIGHT: f32 = 48.;
const MAX_MESSAGE_HEIGHT: f32 = 120.;
/// One line of the sheet's small text, and the fewest characters it holds.
const MESSAGE_LINE_HEIGHT: f32 = 20.;
const MESSAGE_CHARS_PER_LINE: usize = 50;
/// The body's own id: a scroll area needs one.
const BODY_ID: &str = "fields-sheet-body";
/// The state line's and the note's scroll areas.
pub const FIELDS_STATE_BOX_ID: &str = "fields-sheet-state-box";
pub const FIELDS_NOTE_BOX_ID: &str = "fields-sheet-note-box";
/// The marks under the state line and the note that say a sentence goes on
/// past what the box shows.
pub const FIELDS_STATE_MORE_ID: &str = "fields-sheet-state-more";
pub const FIELDS_NOTE_MORE_ID: &str = "fields-sheet-note-more";

/// Element id of the row of the field `key`.
pub fn fields_row_id(key: &str) -> ElementId {
    ElementId::Name(format!("fields-row-{key}").into())
}

/// The `Add field` button.
pub const FIELDS_ADD_BUTTON_ID: &str = "fields-sheet-add-field";

/// Element id of the `Add a field` group: its caption, form and button. It is
/// drawn once the daemon's words are read.
pub fn fields_add_id() -> ElementId {
    ElementId::Name("fields-sheet-add".into())
}

/// Element id of the role of the field `key`: the role itself, or the button
/// of the menu that gives one.
pub fn fields_role_id(key: &str) -> ElementId {
    ElementId::Name(format!("fields-role-{key}").into())
}

/// Element id of the entry of the role menu of `key` for `role`.
pub fn fields_role_choice_id(key: &str, role: &str) -> ElementId {
    ElementId::Name(format!("fields-role-{key}-{role}").into())
}

/// Element id of the category of the value row `index`: the category itself,
/// or the button of the menu that gives one.
pub fn fields_category_id(index: usize) -> ElementId {
    ElementId::Name(format!("fields-category-{index}").into())
}

/// Element id of the entry of the category menu of the value row `index` for
/// `category`.
pub fn fields_category_choice_id(index: usize, category: &str) -> ElementId {
    ElementId::Name(format!("fields-category-{index}-{category}").into())
}

/// Element id of the line of the stored override `index`.
pub fn fields_entry_id(index: usize) -> ElementId {
    ElementId::Name(format!("fields-entry-{index}").into())
}

/// Element id of the `Remove` button of the stored override `index`.
pub fn fields_entry_remove_id(index: usize) -> ElementId {
    ElementId::Name(format!("fields-entry-remove-{index}").into())
}

/// Opens the sheet for `request`'s resource: it reads the plugin's overrides,
/// the daemon's vocabulary and, when the resource has a `status` field, that
/// field's values, called in that order. Each lands on its own, given up on
/// after the command timeout: the overrides draw the list, the entries and
/// `Save` as soon as they answer, whatever the catalog does. Until the catalog
/// answers, no role or category is offered, and a cell that would offer one
/// is drawn empty.
pub fn open(services: ShellServices, request: FieldsRequest, window: &mut Window, cx: &mut App) {
    tracing::debug!("a plugin's fields sheet opens");
    let title: SharedString = fields_title(&request.resource_label).into();
    let sheet = cx.new(|cx| FieldsSheet::new(services, request, cx));
    sheet.update(cx, |sheet, cx| sheet.start(window, cx));
    crate::views::overlay::open_dialog(window, cx, move |dialog, _, cx| {
        let on_close = sheet.downgrade();
        let on_cancel = sheet.downgrade();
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
            // Escape closes it, but not while a save is out: its answer would
            // be lost.
            .on_cancel(move |_, _, cx| {
                on_cancel
                    .update(cx, |sheet, _| {
                        let closes = !sheet.saving.is_busy();
                        sheet.closed |= closes;
                        closes
                    })
                    .unwrap_or(true)
            })
            .on_close(move |_, _, cx| {
                let _ = on_close.update(cx, |sheet, _| sheet.closed = true);
            })
            .title(
                // One line, cut: a long resource label never pushes the
                // buttons out of the dialog.
                Label::new(title.clone())
                    .id(FIELDS_SHEET_TITLE_ID)
                    .truncate()
                    .text_color(cx.theme().popover_foreground),
            )
            .content(move |body, _, _| body.child(content.clone()))
    });
}

/// What one of the sheet's reads has come to.
enum Reading<T> {
    Waiting,
    Done(T),
    /// The sentence to say.
    Failed(String),
}

/// What the overrides read gave, and what the sheet edits.
struct Loaded {
    draft: FieldsDraft,
    /// The daemon's sentences about entries it does not apply, and about
    /// entries it applies in part, as shown.
    not_honoured: Vec<String>,
    notes: Vec<String>,
    /// The resource's fields as the model held them at that moment.
    fields: Vec<FieldInfo>,
}

/// What the dialog draws.
struct FieldsSheet {
    services: ShellServices,
    request: FieldsRequest,
    /// The two lines of context.
    context: SharedString,
    loaded: Reading<Loaded>,
    words: Reading<Vocabulary>,
    values: Reading<Vec<String>>,
    overrides_read: CommandSlot,
    words_read: CommandSlot,
    values_read: CommandSlot,
    /// The form that adds a field, made when the daemon's words answer.
    add_form: Option<Entity<InputForm>>,
    /// The save that is out.
    saving: CommandSlot,
    /// What was said last: a refusal, a changed set, or that no answer came.
    note: Option<SharedString>,
    /// The daemon's set is not the one the sheet read: nothing more is sent.
    changed: bool,
    /// The dialog is gone.
    closed: bool,
    _subscriptions: Vec<Subscription>,
}

/// A part of the sheet's text, drawn clean.
fn clean(text: &str) -> String {
    shown_text(text, MAX_SHOWN_LABEL_CHARS)
}

/// How many characters of a daemon's error code the log keeps.
const MAX_LOGGED_CODE_CHARS: usize = 64;

/// A save that failed, logged by the daemon's status and code, or by the
/// link's fixed sentence: never the daemon's message, which can quote a
/// value a person typed.
fn log_refusal(error: &LinkError) {
    match error {
        LinkError::Client(ClientError::Api { status, code, .. }) => tracing::warn!(
            status,
            code = %smithagents_core::text::line(code, MAX_LOGGED_CODE_CHARS),
            "a plugin's overrides were refused"
        ),
        other => tracing::warn!(error = %other.logged(), "a plugin's overrides were refused"),
    }
}

/// A daemon's sentence or the link's, as one line.
fn failure_text(error: &LinkError) -> String {
    shown_text(&command_error_text(error), MAX_SHOWN_MESSAGE_CHARS)
}

impl FieldsSheet {
    fn new(services: ShellServices, request: FieldsRequest, cx: &mut Context<Self>) -> Self {
        let runtime = services
            .meta
            .read(cx)
            .shown_runtime()
            .map_or_else(|| THIS_COMPUTER.to_owned(), runtime_shown_name);
        let context = format!(
            "{}\n{}",
            shown_runtime_line(&runtime),
            fields_context(&request.plugin_name)
        );
        // A dropped connection ends every wait of the sheet's: a save may or
        // may not have been stored.
        let subscriptions = vec![cx.subscribe(
            &services.connection,
            |this, _, event: &ConnectionEvent, _| {
                if matches!(event, ConnectionEvent::Dropped) {
                    this.overrides_read.give_up();
                    this.words_read.give_up();
                    this.values_read.give_up();
                    this.saving.give_up();
                }
            },
        )];
        Self {
            services,
            request,
            context: context.into(),
            loaded: Reading::Waiting,
            words: Reading::Waiting,
            values: Reading::Waiting,
            overrides_read: CommandSlot::new(),
            words_read: CommandSlot::new(),
            values_read: CommandSlot::new(),
            add_form: None,
            saving: CommandSlot::new(),
            note: None,
            changed: false,
            closed: false,
            _subscriptions: subscriptions,
        }
    }

    /// The key of the resource's `status` field in the model now.
    fn status_key(&self, cx: &App) -> Option<String> {
        self.services
            .plugins
            .read(cx)
            .plugins()
            .resource(&self.request.plugin, &self.request.resource)
            .and_then(|resource| status_field(&resource.fields))
            .map(|field| field.key.clone())
    }

    /// Asks the three reads, in order, each on its own.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let status_key = self.status_key(cx);
        let (plugin, resource) = (&self.request.plugin, &self.request.resource);
        let (reads, timeout) = {
            let conn = self.services.connection.read(cx);
            let connected = conn.connection() == Connection::Connected;
            let tools = conn.tool_commands().filter(|_| connected);
            let reads = conn
                .vocabulary_commands()
                .filter(|_| connected)
                .map(|commands| {
                    (
                        commands.plugin_vocabulary(plugin),
                        commands.host_vocabulary(),
                        status_key.and_then(|key| {
                            tools.map(|tools| tools.plugin_values(plugin, resource, &key))
                        }),
                    )
                });
            (reads, conn.command_timeout())
        };
        let Some((overrides, words, values)) = reads else {
            self.loaded = Reading::Failed(NOT_CONNECTED_TEXT.to_owned());
            self.words = Reading::Failed(NOT_CONNECTED_TEXT.to_owned());
            self.values = Reading::Failed(NOT_CONNECTED_TEXT.to_owned());
            return;
        };
        self.overrides_read.spawn_in(
            |this| &mut this.overrides_read,
            (),
            timeout,
            overrides,
            window,
            cx,
            move |this, (), outcome, _, cx| this.overrides_answered(outcome, timeout, cx),
        );
        self.words_read.spawn_in(
            |this| &mut this.words_read,
            (),
            timeout,
            words,
            window,
            cx,
            move |this, (), outcome, window, cx| this.words_answered(outcome, timeout, window, cx),
        );
        match values {
            Some(values) => self.values_read.spawn_in(
                |this| &mut this.values_read,
                (),
                timeout,
                values,
                window,
                cx,
                |this, (), outcome, _, cx| this.values_answered(outcome, cx),
            ),
            None => self.values = Reading::Done(Vec::new()),
        }
    }

    fn overrides_answered(
        &mut self,
        outcome: CommandOutcome<PluginVocabulary>,
        timeout: std::time::Duration,
        cx: &mut Context<Self>,
    ) {
        self.loaded = match outcome {
            CommandOutcome::Answered(read) => {
                let fields = self
                    .services
                    .plugins
                    .read(cx)
                    .plugins()
                    .resource(&self.request.plugin, &self.request.resource)
                    .map(|resource| resource.fields.clone())
                    .unwrap_or_default();
                let shown = |sentences: Vec<String>| -> Vec<String> {
                    sentences
                        .iter()
                        .map(|sentence| shown_text(sentence, MAX_SHOWN_MESSAGE_CHARS))
                        .collect()
                };
                Reading::Done(Loaded {
                    draft: FieldsDraft::new(read.overrides),
                    not_honoured: shown(read.not_honoured),
                    notes: shown(read.notes),
                    fields,
                })
            }
            CommandOutcome::Error(error) => {
                tracing::warn!("cannot read a plugin's overrides: {}", error.logged());
                Reading::Failed(failure_text(&error))
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!("cannot read a plugin's overrides: no answer in {timeout:?}");
                Reading::Failed(DAEMON_SILENT_TEXT.to_owned())
            }
        };
        cx.notify();
    }

    fn words_answered(
        &mut self,
        outcome: CommandOutcome<Vocabulary>,
        timeout: std::time::Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.words = match outcome {
            CommandOutcome::Answered(words) => {
                self.add_form = Some(self.new_add_form(&words, window, cx));
                Reading::Done(words)
            }
            CommandOutcome::Error(error) => {
                tracing::warn!(
                    "cannot read the daemon's roles and categories: {}",
                    error.logged()
                );
                Reading::Failed(failure_text(&error))
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!(
                    "cannot read the daemon's roles and categories: no answer in {timeout:?}"
                );
                Reading::Failed(DAEMON_SILENT_TEXT.to_owned())
            }
        };
        cx.notify();
    }

    fn values_answered(&mut self, outcome: CommandOutcome<ValuesPage>, cx: &mut Context<Self>) {
        self.values = match outcome {
            CommandOutcome::Answered(mut page) => {
                page.values.truncate(MAX_MENU_VALUES);
                Reading::Done(page.values)
            }
            CommandOutcome::Error(error) => {
                tracing::debug!(
                    "cannot read a field's values for the fields sheet: {}",
                    error.logged()
                );
                Reading::Failed(failure_text(&error))
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::debug!(
                    "cannot read a field's values for the fields sheet: no answer in time"
                );
                Reading::Failed(DAEMON_SILENT_TEXT.to_owned())
            }
        };
        cx.notify();
    }

    /// Whether `Save` is on: the overrides answered and something changed, no
    /// save is out, and the daemon's set is still the one the sheet read.
    fn can_save(&self) -> bool {
        matches!(&self.loaded, Reading::Done(loaded) if loaded.draft.changed())
            && !self.saving.is_busy()
            && !self.changed
    }

    /// The draft, while nothing is out; `None` otherwise.
    fn editable(&mut self) -> Option<(&str, &mut FieldsDraft)> {
        if self.saving.is_busy() {
            return None;
        }
        match &mut self.loaded {
            Reading::Done(loaded) => Some((self.request.resource.as_str(), &mut loaded.draft)),
            _ => None,
        }
    }

    fn give_role(&mut self, key: &str, role: &str, cx: &mut Context<Self>) {
        if let Some((kind, draft)) = self.editable() {
            draft.give_role(kind, key, role);
            cx.notify();
        }
    }

    fn give_category(&mut self, field: &str, value: &str, category: &str, cx: &mut Context<Self>) {
        if let Some((kind, draft)) = self.editable() {
            draft.give_category(kind, field, value, category);
            cx.notify();
        }
    }

    fn remove(&mut self, entry: &EntryId, cx: &mut Context<Self>) {
        if let Some((_, draft)) = self.editable() {
            draft.remove(entry);
            cx.notify();
        }
    }

    /// The form that adds a field, empty, over the roles in `words`.
    fn new_add_form(
        &self,
        words: &Vocabulary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputForm> {
        let (services, fields) = (self.services.clone(), add_field_form(words));
        cx.new(|cx| InputForm::new(services, fields, window, cx))
    }

    /// Adds what the form holds to the draft, or draws every problem under
    /// its boxes and adds nothing. After an add the form is made again, empty.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving.is_busy() {
            return;
        }
        let Some(form) = self.add_form.clone() else {
            return;
        };
        let added = form.read(cx).values(cx).and_then(|values| {
            let (Reading::Done(loaded), Reading::Done(words)) = (&mut self.loaded, &self.words)
            else {
                return Ok(false);
            };
            let kind = self.request.resource.as_str();
            let shown = field_rows(&loaded.fields, kind, &loaded.draft, words);
            loaded
                .draft
                .add_field(kind, &shown, words, &values)
                .map(|()| true)
        });
        match added {
            Ok(true) => {
                tracing::debug!("a field is added in the fields sheet");
                if let Reading::Done(words) = &self.words {
                    self.add_form = Some(self.new_add_form(words, window, cx));
                }
            }
            Ok(false) => {}
            Err(problems) => {
                tracing::debug!(
                    problems = problems.len(),
                    "a field typed into the fields sheet was refused"
                );
                form.update(cx, |form, cx| form.show_problems(problems, cx));
            }
        }
        cx.notify();
    }

    /// Sends the draft whole, over the set the sheet read.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save() {
            return;
        }
        let Reading::Done(loaded) = &self.loaded else {
            return;
        };
        let (read, send) = (loaded.draft.read().clone(), loaded.draft.to_send());
        let entries: usize = send
            .resources
            .iter()
            .map(|resource| resource.fields.len() + resource.values.len())
            .sum();
        self.note = None;
        let (future, timeout) = {
            let conn = self.services.connection.read(cx);
            let connected = conn.connection() == Connection::Connected;
            let future = conn
                .vocabulary_commands()
                .filter(|_| connected)
                .map(|commands| commands.save_plugin_vocabulary(&self.request.plugin, read, send));
            (future, conn.command_timeout())
        };
        let Some(future) = future else {
            self.note = Some(NOT_CONNECTED_TEXT.into());
            cx.notify();
            return;
        };
        tracing::debug!(entries, "a plugin's overrides are sent");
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

    /// What a save came to: Saved and NotRebuilt close the sheet and say it
    /// in the status bar; a changed set, a refusal and silence stay.
    fn finished(
        &mut self,
        outcome: CommandOutcome<VocabularySaved>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(saved) => self.answered(saved, window, cx),
            CommandOutcome::Error(error) => {
                log_refusal(&error);
                self.note = Some(failure_text(&error).into());
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!("the daemon did not answer a save of a plugin's overrides in time");
                self.note = Some(SAVE_SILENT_TEXT.into());
            }
        }
        cx.notify();
    }

    /// The daemon's answer to a save.
    fn answered(&mut self, saved: VocabularySaved, window: &mut Window, cx: &mut Context<Self>) {
        let label = &self.request.resource_label;
        match saved {
            VocabularySaved::Saved(_) => {
                tracing::debug!("a plugin's overrides were saved");
                let said = StatusMessage::info(saved_text(label));
                self.say_and_close(said, window, cx);
            }
            VocabularySaved::NotRebuilt(sentence) => {
                tracing::warn!("a plugin's overrides were saved but not every value was rebuilt");
                let said = StatusMessage::error(not_rebuilt_text(label, &sentence));
                self.say_and_close(said, window, cx);
            }
            VocabularySaved::Changed(_) => {
                tracing::debug!(
                    "a plugin's overrides changed since the sheet read them; nothing sent"
                );
                self.changed = true;
                self.note = Some(CHANGED_TEXT.into());
            }
        }
    }

    /// Says `message` in the status bar and closes the sheet.
    fn say_and_close(
        &mut self,
        message: StatusMessage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_status(message, false, cx);
        });
        if !self.closed {
            window.close_dialog(cx);
        }
    }
}

/// The colours the sheet draws its text in.
struct Paints {
    muted: Hsla,
    destructive: Hsla,
}

/// How high a message box (the state line, the note) may be in a window
/// `window_height` high: twelve in a hundred of it, from [`MIN_MESSAGE_HEIGHT`] (the
/// smallest window the app allows) to [`MAX_MESSAGE_HEIGHT`].
fn message_cap(window_height: f32) -> f32 {
    (window_height * MESSAGE_SHARE).clamp(MIN_MESSAGE_HEIGHT, MAX_MESSAGE_HEIGHT)
}

/// Whether a sentence of `chars` characters is longer than the lines a box
/// `cap` high shows. A line holds about 50 characters at the narrowest, so a
/// sentence a box cuts is never missed; one that only just fits may be marked.
fn goes_on(chars: usize, cap: f32) -> bool {
    chars > (cap / MESSAGE_LINE_HEIGHT).floor() as usize * MESSAGE_CHARS_PER_LINE
}

/// `message`, a sentence of `chars` characters, in a box at most `cap` high
/// that scrolls past it, so that a long sentence never pushes the buttons out
/// of the dialog. When the sentence is longer than the box shows, a `…` as the
/// box's last line (named by the second of `ids`) says it goes on; it takes
/// its place inside `cap`.
fn bounded(
    ids: (&'static str, &'static str),
    cap: f32,
    chars: usize,
    muted: Hsla,
    message: impl IntoElement,
) -> AnyElement {
    let (id, more_id) = ids;
    let more = goes_on(chars, cap).then(|| {
        div()
            .id(more_id)
            .test_support()
            .flex_none()
            .text_sm()
            .text_color(muted)
            .child("…")
    });
    v_flex()
        .id(id)
        .test_support()
        .w_full()
        .flex_none()
        .max_h(px(cap))
        .child(
            div()
                .id(ElementId::Name(format!("{id}-text").into()))
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(message),
        )
        .children(more)
        .into_any_element()
}

/// A caption over a part of the sheet.
fn caption(text: impl Into<SharedString>, muted: Hsla) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(muted)
        .child(text.into())
}

/// A group of the daemon's sentences under `caption`, named by all of them;
/// `None` when there is none.
fn sentence_group(
    id: &'static str,
    title: &str,
    sentences: &[String],
    muted: Hsla,
) -> Option<AnyElement> {
    if sentences.is_empty() {
        return None;
    }
    let named: Vec<&str> = std::iter::once(title)
        .chain(sentences.iter().map(String::as_str))
        .collect();
    Some(
        v_flex()
            .id(id)
            .role(Role::Group)
            .test_support()
            .aria_label(SharedString::from(named.join("\n")))
            .w_full()
            .gap_1()
            .child(caption(title.to_owned(), muted))
            .children(sentences.iter().map(|sentence| {
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(SharedString::from(sentence.clone()))
            }))
            .into_any_element(),
    )
}

/// What a field's role cell says: the role, or the label of the menu button
/// or of the choice that none fits. `None` while the roles are not offered
/// (the catalog is not read) and the cell has no role.
fn role_text(role: &RoleCell, offered: bool) -> Option<String> {
    match role {
        RoleCell::Plugin(role) | RoleCell::Given(role) => Some(clean(role)),
        RoleCell::Choose(_) if offered => Some(GIVE_ROLE_LABEL.to_owned()),
        RoleCell::NoneFits if offered => Some(NO_ROLE_LABEL.to_owned()),
        RoleCell::Choose(_) | RoleCell::NoneFits => None,
    }
}

/// What a value's category cell says, as [`role_text`] does of a role's.
fn category_text(category: &CategoryCell, offered: bool) -> Option<String> {
    match category {
        CategoryCell::Plugin(category) | CategoryCell::Given(category) => Some(clean(category)),
        CategoryCell::Choose(choices) if offered && !choices.is_empty() => {
            Some(GIVE_CATEGORY_LABEL.to_owned())
        }
        CategoryCell::Choose(_) => None,
    }
}

impl FieldsSheet {
    /// The two lines of context, one element named by both.
    fn context(&self, paints: &Paints) -> impl IntoElement {
        v_flex()
            .id(FIELDS_CONTEXT_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(self.context.clone())
            .w_full()
            .flex_none()
            .gap_1()
            .children(self.context.lines().map(|line| {
                div()
                    .text_sm()
                    .text_color(paints.muted)
                    .child(SharedString::from(line.to_owned()))
            }))
    }

    /// Reading, the overrides' failure, else the catalog's.
    fn state_line(&self, paints: &Paints, cap: f32) -> Option<AnyElement> {
        let (text, failed) = match (&self.loaded, &self.words) {
            (Reading::Waiting, _) => (READING_TEXT.to_owned(), false),
            (Reading::Failed(text), _) | (Reading::Done(_), Reading::Failed(text)) => {
                (text.clone(), true)
            }
            (Reading::Done(_), _) => return None,
        };
        let color = if failed {
            paints.destructive
        } else {
            paints.muted
        };
        let chars = text.chars().count();
        Some(bounded(
            (FIELDS_STATE_BOX_ID, FIELDS_STATE_MORE_ID),
            cap,
            chars,
            paints.muted,
            Label::new(SharedString::from(text))
                .id(FIELDS_STATE_ID)
                .text_sm()
                .text_color(color),
        ))
    }

    /// The sheet's body, which takes the height left and scrolls: the fields,
    /// the values of the `status` field, every stored override and the
    /// daemon's sentences. `None` until the overrides answer, and when they
    /// failed.
    fn body(&self, paints: &Paints, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Reading::Done(loaded) = &self.loaded else {
            return None;
        };
        let empty = Vocabulary {
            roles: Vec::new(),
            shapes: Vec::new(),
            categories: Vec::new(),
            tones: Vec::new(),
        };
        let (words, offered) = match &self.words {
            Reading::Done(words) => (words, true),
            _ => (&empty, false),
        };
        Some(
            v_flex()
                .id(BODY_ID)
                .test_support()
                .w_full()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap_3()
                .child(self.fields_part(loaded, words, offered, paints, cx))
                .children(self.values_part(loaded, words, offered, paints, cx))
                .child(self.entries_part(loaded, paints, cx))
                .children(sentence_group(
                    FIELDS_NOT_APPLIED_ID,
                    NOT_APPLIED_CAPTION,
                    &loaded.not_honoured,
                    paints.muted,
                ))
                .children(sentence_group(
                    FIELDS_IN_PART_ID,
                    IN_PART_CAPTION,
                    &loaded.notes,
                    paints.muted,
                ))
                .into_any_element(),
        )
    }

    /// The caption `Fields`, a row for each field and, while the catalog is
    /// read, the line that says so.
    fn fields_part(
        &self,
        loaded: &Loaded,
        words: &Vocabulary,
        offered: bool,
        paints: &Paints,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = field_rows(&loaded.fields, &self.request.resource, &loaded.draft, words);
        let reading = matches!(self.words, Reading::Waiting).then(|| {
            Label::new(WORDS_READING_TEXT)
                .id(FIELDS_WORDS_ID)
                .text_sm()
                .text_color(paints.muted)
        });
        v_flex()
            .w_full()
            .gap_1p5()
            .child(caption(FIELDS_CAPTION, paints.muted))
            .children(
                rows.iter()
                    .map(|row| self.field_row(row, offered, paints, cx)),
            )
            .children(reading)
            .children(self.add_part(paints, cx))
            .into_any_element()
    }

    /// The `Add a field` group: its caption, the form and its button. `None`
    /// until the daemon's words are read, since the roles and the form's
    /// choices are theirs.
    fn add_part(&self, paints: &Paints, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.add_form.clone()?;
        let button = Button::new(FIELDS_ADD_BUTTON_ID)
            .label(ADD_BUTTON_LABEL)
            .outline()
            .small()
            .disabled(self.saving.is_busy())
            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        Some(
            v_flex()
                .id(fields_add_id())
                .role(Role::Group)
                .test_support()
                .aria_label(SharedString::from(ADD_CAPTION))
                .w_full()
                .gap_1p5()
                .child(caption(ADD_CAPTION, paints.muted))
                .child(form)
                .child(h_flex().w_full().child(button))
                .into_any_element(),
        )
    }

    /// A field's row: its label over `key · type`, then its role.
    fn field_row(
        &self,
        row: &FieldRowVm,
        offered: bool,
        paints: &Paints,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (key, ty) = (clean(&row.key), clean(&row.ty));
        let role = role_text(&row.role, offered);
        let mut name = match &role {
            Some(role) => format!("{}: {key} · {ty}, {role}", row.label),
            None => format!("{}: {key} · {ty}", row.label),
        };
        let mut detail = format!("{key} · {ty}");
        if row.added {
            name.push_str(&format!(", {ADDED_MARK}"));
            detail.push_str(&format!(" · {ADDED_MARK}"));
        }
        let cell = role.map(|role| self.role_cell(row, &role, cx));
        h_flex()
            .id(fields_row_id(&row.key))
            .role(Role::Group)
            .test_support()
            .aria_label(SharedString::from(name))
            .w_full()
            .gap_2()
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().child(SharedString::from(row.label.clone())))
                    .child(
                        div()
                            .text_xs()
                            .text_color(paints.muted)
                            .child(SharedString::from(detail)),
                    ),
            )
            .children(cell)
            .into_any_element()
    }

    /// A role cell: text for a role given, else the menu of the roles that
    /// fit (its button reads `text`) or `text` alone when none fits.
    fn role_cell(&self, row: &FieldRowVm, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let RoleCell::Choose(roles) = &row.role else {
            return Label::new(SharedString::from(text.to_owned()))
                .id(fields_role_id(&row.key))
                .text_sm()
                .into_any_element();
        };
        let (sheet, key, roles) = (cx.entity().downgrade(), row.key.clone(), roles.clone());
        let trigger = Button::new(fields_role_id(&row.key))
            .label(text.to_owned())
            .outline()
            .small()
            .dropdown_caret(true)
            .disabled(self.saving.is_busy());
        crate::views::overlay::dropdown_menu(trigger, move |mut menu, _, _| {
            for role in &roles {
                let (sheet, key, chosen) = (sheet.clone(), key.clone(), role.clone());
                menu = menu.item(
                    menu_entry(fields_role_choice_id(&key, role), clean(role)).on_click(
                        move |_, _, cx| {
                            let _ =
                                sheet.update(cx, |sheet, cx| sheet.give_role(&key, &chosen, cx));
                        },
                    ),
                );
            }
            menu
        })
        .into_any_element()
    }

    /// The values of the `status` field: its caption and a row for each,
    /// and the sentence that the stored records' values could not be read.
    /// `None` when the resource has no `status` field.
    fn values_part(
        &self,
        loaded: &Loaded,
        words: &Vocabulary,
        offered: bool,
        paints: &Paints,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let field = status_field(&loaded.fields)?;
        let seen: &[String] = match &self.values {
            Reading::Done(seen) => seen,
            _ => &[],
        };
        let rows = value_rows(field, &self.request.resource, seen, &loaded.draft, words);
        let unread = matches!(self.values, Reading::Failed(_)).then(|| {
            Label::new(VALUES_UNREAD_TEXT)
                .id(FIELDS_VALUES_NOTE_ID)
                .text_sm()
                .text_color(paints.muted)
        });
        Some(
            v_flex()
                .w_full()
                .gap_1p5()
                .child(caption(values_caption(&field.label), paints.muted))
                .children(
                    rows.iter()
                        .enumerate()
                        .map(|(index, row)| self.value_row(index, &field.key, row, offered, cx)),
                )
                .children(unread)
                .into_any_element(),
        )
    }

    /// A value's row: its label, then its category.
    fn value_row(
        &self,
        index: usize,
        field: &str,
        row: &ValueRowVm,
        offered: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let category = category_text(&row.category, offered);
        let name = match &category {
            Some(category) => format!("{}, {category}", row.label),
            None => row.label.clone(),
        };
        let cell = category.map(|text| self.category_cell(index, field, row, &text, cx));
        h_flex()
            .id(ElementId::Name(format!("fields-value-{index}").into()))
            .role(Role::Group)
            .test_support()
            .aria_label(SharedString::from(name))
            .w_full()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .child(SharedString::from(row.label.clone())),
            )
            .children(cell)
            .into_any_element()
    }

    /// A category cell: text for one given, else the menu of the daemon's
    /// categories (its button reads `text`).
    fn category_cell(
        &self,
        index: usize,
        field: &str,
        row: &ValueRowVm,
        text: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let CategoryCell::Choose(categories) = &row.category else {
            return Label::new(SharedString::from(text.to_owned()))
                .id(fields_category_id(index))
                .text_sm()
                .into_any_element();
        };
        let (sheet, field, value) = (cx.entity().downgrade(), field.to_owned(), row.value.clone());
        let categories = categories.clone();
        let trigger = Button::new(fields_category_id(index))
            .label(text.to_owned())
            .outline()
            .small()
            .dropdown_caret(true)
            .disabled(self.saving.is_busy());
        crate::views::overlay::dropdown_menu(trigger, move |mut menu, _, _| {
            for category in &categories {
                let (sheet, field, value, chosen) = (
                    sheet.clone(),
                    field.clone(),
                    value.clone(),
                    category.clone(),
                );
                menu = menu.item(
                    menu_entry(fields_category_choice_id(index, category), clean(category))
                        .on_click(move |_, _, cx| {
                            let _ = sheet.update(cx, |sheet, cx| {
                                sheet.give_category(&field, &value, &chosen, cx)
                            });
                        }),
                );
            }
            menu
        })
        .into_any_element()
    }

    /// The caption of every stored override, and a line for each with its
    /// `Remove`, or that there are none.
    fn entries_part(&self, loaded: &Loaded, paints: &Paints, cx: &mut Context<Self>) -> AnyElement {
        let rows = entry_rows(&loaded.draft);
        let none = rows.is_empty().then(|| {
            Label::new(NO_ENTRIES_TEXT)
                .id(FIELDS_NO_ENTRIES_ID)
                .text_sm()
                .text_color(paints.muted)
        });
        v_flex()
            .w_full()
            .gap_1p5()
            .child(caption(ENTRIES_CAPTION, paints.muted))
            .children(
                rows.iter()
                    .enumerate()
                    .map(|(index, row)| self.entry_row(index, row, cx)),
            )
            .children(none)
            .into_any_element()
    }

    /// A stored override's line, named by its text, with its `Remove`.
    fn entry_row(&self, index: usize, row: &EntryRowVm, cx: &mut Context<Self>) -> AnyElement {
        let id = row.id.clone();
        let remove = Button::new(fields_entry_remove_id(index))
            .label(REMOVE_LABEL)
            .ghost()
            .small()
            .disabled(self.saving.is_busy())
            .on_click(cx.listener(move |this, _, _, cx| this.remove(&id, cx)));
        h_flex()
            .id(fields_entry_id(index))
            .role(Role::Group)
            .test_support()
            .aria_label(SharedString::from(row.text.clone()))
            .w_full()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .child(SharedString::from(row.text.clone())),
            )
            .child(remove)
            .into_any_element()
    }

    /// `Cancel` and `Save`; Enter never presses `Save`. `Save` goes while the
    /// overrides could not be read.
    fn buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let save = (!matches!(self.loaded, Reading::Failed(_))).then(|| {
            without_enter(
                Button::new(FIELDS_SAVE_ID)
                    .label(SAVE_LABEL)
                    .primary()
                    .disabled(!self.can_save())
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
        });
        let cancel = Button::new(FIELDS_CANCEL_ID)
            .label(CANCEL_LABEL)
            .outline()
            .disabled(self.saving.is_busy())
            .on_click(cx.listener(|this, _, window, cx| {
                this.closed = true;
                window.close_dialog(cx);
            }));
        h_flex()
            .w_full()
            .flex_none()
            .gap_2()
            .justify_end()
            .child(cancel)
            .children(save)
    }
}

impl Render for FieldsSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let paints = Paints {
            muted: token_paint(native, "muted-foreground", cx),
            destructive: token_paint(native, "destructive", cx),
        };
        let limit = (f32::from(window.viewport_size().height) - FIELDS_SHEET_CHROME).max(0.);
        let replaces = matches!(self.loaded, Reading::Done(_)).then(|| {
            Label::new(replaces_text(&self.request.plugin_name))
                .id(FIELDS_REPLACES_ID)
                .flex_none()
                .text_sm()
                .text_color(paints.muted)
        });
        let cap = message_cap(f32::from(window.viewport_size().height));
        let note = self.note.clone().map(|note| {
            bounded(
                (FIELDS_NOTE_BOX_ID, FIELDS_NOTE_MORE_ID),
                cap,
                note.chars().count(),
                paints.muted,
                Label::new(note)
                    .id(FIELDS_NOTE_ID)
                    .text_sm()
                    .text_color(paints.destructive),
            )
        });
        v_flex()
            .id(FIELDS_SHEET_ID)
            .test_support()
            .w_full()
            .max_h(px(limit))
            .gap_3()
            .child(self.context(&paints))
            .children(self.state_line(&paints, cap))
            .children(self.body(&paints, cx))
            .children(replaces)
            .children(note)
            .child(self.buttons(cx))
    }
}
