//! The Record panel's links: what the daemon says the record shown links to
//! (the open agents and the intents it was made for, found by repository,
//! branch and folder), and the buttons that open them. The module doc of
//! [`super`] says what each offers.
//!
//! The pane keeps one ask, for the record shown. It holds what it was asked
//! for (the record, its resource's fields, and [`LinkBasis`], what a link
//! depends on in the model), and the daemon's answer. An ask for another
//! record, another copy of it or other fields is dropped, and its answer
//! never drawn. When only the basis moves (an agent or an intent came or
//! went) the last answer stays drawn, through the model's agents and
//! intents, while the record is asked again after the rest. A turn of an
//! agent moves nothing, so asks nothing.

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::Sizable as _;
use gpui_kit::{AnyElement, App, Context, IntoElement, Task, WeakEntity, Window};
use smithagents_client::ClientError;
use smithagents_core::ids::{AgentId, IntentId};
use smithagents_core::plugin::{FieldInfo, RecordLinks, ResourceItem};

use super::{RecordKey, RecordPanel, MATCH_REST};
use crate::link::LinkError;
use crate::model::Action;
use crate::record_actions_vm::{
    agent_entry_text, host_action_id, intent_entry_text, link_actions, link_basis,
    open_agent_entry_id, open_intent_entry_id, HostAction, LinkBasis, OPEN_AGENT_LABEL,
    OPEN_INTENT_LABEL,
};
use crate::shell_state::{SelectedRecord, ShellDispatcher};
use crate::views::answered;
use crate::views::input_form::menu_entry;

/// What the links were asked for: the record as drawn, its resource's
/// fields, and what a link depends on in the model.
#[derive(Debug, Clone, PartialEq)]
struct Asked {
    record: RecordKey,
    item: ResourceItem,
    fields: Vec<FieldInfo>,
    basis: LinkBasis,
}

impl Asked {
    /// Whether the links were asked for `record` as it is drawn, with its
    /// resource's `fields`. The draw repeats this check, so an answer for
    /// another record, copy or fields is never drawn, whatever the pane kept.
    fn is_for(&self, record: &SelectedRecord, fields: &[FieldInfo]) -> bool {
        self.record == RecordKey::of(record) && self.item == record.item && self.fields == fields
    }
}

/// What the links were asked for, against what is shown now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Compared {
    /// The same: nothing to ask again.
    Same,
    /// The same record, copy and fields; only what a link depends on in the
    /// model moved.
    BasisMoved,
    /// Another record, copy or fields, or no record at all.
    Other,
}

/// What the pane asked the daemon of the record shown, and its answer.
pub(super) struct Links {
    asked: Asked,
    answer: Linked,
    /// The last answer of the daemon's for this record, drawn while the
    /// links are asked again after the basis moved.
    before: Option<RecordLinks>,
}

enum Linked {
    /// Not asked yet: the record has not stayed the one shown for
    /// [`MATCH_REST`]. Dropping the wait drops the ask before it is made.
    Resting { _wait: Task<()> },
    /// Asked, not answered yet. Dropping the wait drops the ask: an answer
    /// that comes after is never used.
    Asking { _wait: Task<()> },
    /// What the record links to.
    Found(RecordLinks),
    /// No button: the daemon refused the read.
    Nothing,
    /// No button, and no answer of the daemon's: no link, a link error, or
    /// no answer in time. Dropped when the connection returns, so the
    /// record is asked again ([`RecordPanel::drop_unanswered_links`]).
    Unanswered,
}

impl Links {
    /// The links to draw, when there are any: the daemon's answer, or the
    /// one before it while the record is asked again.
    fn drawable(&self) -> Option<&RecordLinks> {
        match &self.answer {
            Linked::Found(links) => Some(links),
            Linked::Resting { .. } | Linked::Asking { .. } => self.before.as_ref(),
            Linked::Nothing | Linked::Unanswered => None,
        }
    }
}

impl Links {
    /// The links to draw for `record` as it is drawn, with its resource's
    /// `fields`: [`Self::drawable`], and only when they were asked for that
    /// record, copy and fields, whatever the pane kept.
    fn drawable_for(&self, record: &SelectedRecord, fields: &[FieldInfo]) -> Option<&RecordLinks> {
        if !self.asked.is_for(record, fields) {
            return None;
        }
        self.drawable()
    }
}

impl RecordPanel {
    /// `asked` against what is shown now, compared in place: nothing of the
    /// record or its fields is copied, as this runs at every notification of
    /// an agent or an intent.
    fn compared_now(&self, asked: &Asked, cx: &App) -> Compared {
        let plugins_state = self.services.plugins.read(cx);
        let Some(record) = plugins_state.selected_record() else {
            return Compared::Other;
        };
        let fields = plugins_state
            .plugins()
            .resource(&record.plugin_id, &record.resource)
            .map_or(&[][..], |resource| resource.fields.as_slice());
        if !asked.is_for(record, fields) {
            return Compared::Other;
        }
        let agents = self.services.agents.read(cx).agents();
        let intents = self.services.intents.read(cx).intents();
        if asked.basis == link_basis(&agents, &intents) {
            Compared::Same
        } else {
            Compared::BasisMoved
        }
    }

    /// What the links of the record shown are asked for now; `None` when no
    /// record is selected.
    fn asked_now(&self, cx: &App) -> Option<Asked> {
        let plugins_state = self.services.plugins.read(cx);
        let record = plugins_state.selected_record()?;
        let fields = plugins_state
            .plugins()
            .resource(&record.plugin_id, &record.resource)
            .map_or(&[][..], |resource| resource.fields.as_slice())
            .to_vec();
        let agents = self.services.agents.read(cx).agents();
        let intents = self.services.intents.read(cx).intents();
        Some(Asked {
            record: RecordKey::of(record),
            item: record.item.clone(),
            fields,
            basis: link_basis(&agents, &intents),
        })
    }

    /// Drops an in-flight ask when the connection drops so it does not stay
    /// stuck in [`Linked::Asking`] across reconnects.
    pub(super) fn drop_asking_links(&mut self) {
        if let Some(kept) = self.links.as_mut() {
            if matches!(kept.answer, Linked::Asking { .. }) {
                tracing::debug!(
                    "the connection dropped; a record's links being asked are marked unanswered"
                );
                kept.answer = Linked::Unanswered;
                kept.before = None;
            }
        }
    }

    /// Drops kept links that drew nothing for want of the daemon's answer
    /// ([`Linked::Unanswered`]): the connection is back, and the next frame
    /// that shows the record asks again.
    pub(super) fn drop_unanswered_links(&mut self) {
        if self
            .links
            .as_ref()
            .is_some_and(|kept| matches!(kept.answer, Linked::Unanswered))
        {
            tracing::debug!("the connection is back; a record's unanswered links are dropped");
            self.links = None;
        }
    }

    /// Keeps the links of the record shown: drops those asked for another
    /// record, copy or fields; when only what a link depends on in the model
    /// changed, keeps the last answer to draw. Then, when nothing is kept,
    /// waits [`MATCH_REST`] and asks then ([`Self::ask_links`]), unless the
    /// pane shows something else now (no rest begins), or the selection has
    /// moved on, or the pane shows something else, by then.
    /// Whatever the daemon answers, it is not asked again until the record,
    /// its fields or the basis changes.
    pub(super) fn keep_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = match self.links.take() {
            Some(kept) => match self.compared_now(&kept.asked, cx) {
                Compared::Same => {
                    self.links = Some(kept);
                    return;
                }
                Compared::BasisMoved => kept.drawable().cloned(),
                Compared::Other => {
                    tracing::debug!("the record shown changed; its links are dropped");
                    None
                }
            },
            None => None,
        };
        let Some(asked) = self.asked_now(cx) else {
            return;
        };
        // No rest while the pane shows something else, or the dock is
        // closed: the change that shows the record again asks.
        if !(self.shows(&asked.record, cx) && self.services.chrome.read(cx).right_dock_open()) {
            return;
        }
        let rest = cx.background_executor().timer(MATCH_REST);
        let wait = cx.spawn_in(window, async move |this, cx| {
            rest.await;
            let _ = this.update_in(cx, |this, window, cx| this.ask_links(window, cx));
        });
        self.links = Some(Links {
            asked,
            answer: Linked::Resting { _wait: wait },
            before,
        });
    }

    /// The record shown has rested for [`MATCH_REST`]: asks the daemon once
    /// what it links to (a read), at most the shell's command timeout.
    /// Nothing unless the kept links are still resting, for the record as it
    /// is shown; and while the pane does not show it (the right dock shows
    /// something else, or is closed), they are dropped instead; the next change
    /// that shows the record (or any change the pane observes) rests anew.
    fn ask_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = self
            .links
            .as_ref()
            .filter(|kept| matches!(kept.answer, Linked::Resting { .. }))
            .map(|kept| kept.asked.clone())
        else {
            return;
        };
        if self.compared_now(&asked, cx) != Compared::Same {
            self.keep_links(window, cx);
            return;
        }
        if !(self.shows(&asked.record, cx) && self.focus.is_rendered(window)) {
            tracing::debug!("the pane no longer shows the record; its links are not asked");
            self.links = None;
            return;
        }
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.tool_commands().map(|commands| {
                    commands.record_links(
                        &asked.record.plugin,
                        &asked.record.resource,
                        &asked.record.id,
                    )
                }),
                conn.command_timeout(),
            )
        };
        let answer = match command {
            Some(command) => {
                // Nothing of the record: its id is the plugin's text, and
                // travels in the request's address.
                tracing::debug!("asking what a record links to");
                let timer = cx.background_executor().timer(timeout);
                let wait = cx.spawn(async move |this, cx| {
                    let answer = answered(command, timer).await;
                    let _ = this.update(cx, |this, cx| this.finish_links(answer, cx));
                });
                Linked::Asking { _wait: wait }
            }
            None => Linked::Unanswered,
        };
        if let Some(kept) = self.links.as_mut() {
            kept.answer = answer;
            if matches!(kept.answer, Linked::Unanswered) {
                kept.before = None;
            }
        }
    }

    /// The answer of the kept links' ask; `None` when it did not come in
    /// time. What is not the daemon's answer (a link error, no answer in
    /// time) is [`Linked::Unanswered`]; a refusal is [`Linked::Nothing`].
    fn finish_links(
        &mut self,
        answer: Option<Result<RecordLinks, LinkError>>,
        cx: &mut Context<Self>,
    ) {
        let Some(kept) = self.links.as_mut() else {
            return;
        };
        if !matches!(kept.answer, Linked::Asking { .. }) {
            return;
        }
        kept.answer = match answer {
            Some(Ok(links)) => {
                tracing::debug!(
                    agents = links.agents.len(),
                    intents = links.intents.len(),
                    "a record's links read"
                );
                Linked::Found(links)
            }
            Some(Err(e)) => failed(&e),
            None => {
                tracing::debug!("the daemon did not answer a record's links in time");
                Linked::Unanswered
            }
        };
        kept.before = None;
        cx.notify();
    }

    /// The buttons of what `record`, with its resource's `fields`, links to:
    /// `Open agent`, then `Open intent`. Only what the kept links were asked
    /// for, for this record as it is drawn, and only the agents and intents
    /// the model holds now. Nothing is sent by drawing them, and they stay
    /// on while a command of the pane waits: pressing one sends nothing.
    pub(super) fn link_buttons(
        &self,
        record: &SelectedRecord,
        fields: &[FieldInfo],
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(kept) = self.links.as_ref() else {
            return Vec::new();
        };
        let Some(links) = kept.drawable_for(record, fields) else {
            return Vec::new();
        };
        let agents_state = self.services.agents.read(cx);
        let intents_state = self.services.intents.read(cx);
        let agents = agents_state.agents();
        let intents = intents_state.intents();
        link_actions(links, &agents, &intents)
            .into_iter()
            .filter_map(|action| match action {
                HostAction::OpenAgent { agents: ids } => {
                    let entries = ids
                        .iter()
                        .filter_map(|id| agents.iter().find(|agent| agent.id == *id))
                        .map(|agent| (agent.id, agent_entry_text(agent)))
                        .collect();
                    Some(self.open_agent_button(entries, cx))
                }
                HostAction::OpenIntent { intents: ids } => {
                    let entries = ids
                        .iter()
                        .filter_map(|id| intents.iter().find(|intent| intent.id == *id))
                        .map(|intent| (intent.id, intent_entry_text(intent)))
                        .collect();
                    Some(self.open_intent_button(entries, cx))
                }
                HostAction::CreateIntent
                | HostAction::StartAgent { .. }
                | HostAction::Clone { .. } => None,
            })
            .collect()
    }

    /// `Open agent`: one agent is a button that opens its chat, several are
    /// the same button opening a menu of their names.
    fn open_agent_button(&self, entries: Vec<(AgentId, String)>, cx: &Context<Self>) -> AnyElement {
        let id = host_action_id(&HostAction::OpenAgent { agents: Vec::new() });
        let button = Button::new(id).label(OPEN_AGENT_LABEL).outline().small();
        match entries.as_slice() {
            [(only, _)] => {
                let only = *only;
                button
                    .on_click(cx.listener(move |this, _, _, cx| this.open_linked_agent(only, cx)))
                    .into_any_element()
            }
            _ => {
                let pane = cx.entity().downgrade();
                crate::views::overlay::dropdown_menu(
                    button.dropdown_caret(true),
                    move |menu, _, _| agent_menu(menu, &entries, &pane),
                )
                .into_any_element()
            }
        }
    }

    /// `Open intent`, as [`Self::open_agent_button`] is `Open agent`.
    fn open_intent_button(
        &self,
        entries: Vec<(IntentId, String)>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = host_action_id(&HostAction::OpenIntent {
            intents: Vec::new(),
        });
        let button = Button::new(id).label(OPEN_INTENT_LABEL).outline().small();
        match entries.as_slice() {
            [(only, _)] => {
                let only = *only;
                button
                    .on_click(cx.listener(move |this, _, _, cx| this.open_linked_intent(only, cx)))
                    .into_any_element()
            }
            _ => {
                let pane = cx.entity().downgrade();
                crate::views::overlay::dropdown_menu(
                    button.dropdown_caret(true),
                    move |menu, _, _| intent_menu(menu, &entries, &pane),
                )
                .into_any_element()
            }
        }
    }

    /// Opens the chat of the linked agent `id`, unless the model no longer
    /// holds it. Asks nothing first.
    fn open_linked_agent(&mut self, id: AgentId, cx: &mut Context<Self>) {
        if !self.services.agents.read(cx).has_agent(id) {
            tracing::debug!("the linked agent is no longer in the model; nothing opened");
            return;
        }
        tracing::debug!("opening a linked agent");
        ShellDispatcher::dispatch(&self.services, Action::OpenTab(id), cx);
    }

    /// Opens the view of the linked intent `id`, unless the model no longer
    /// holds it. Asks nothing first.
    fn open_linked_intent(&mut self, id: IntentId, cx: &mut Context<Self>) {
        if self.services.intents.read(cx).intent(id).is_none() {
            tracing::debug!("the linked intent is no longer in the model; nothing opened");
            return;
        }
        tracing::debug!("opening a linked intent");
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.open_intent(id, cx));
    }
}

/// What a failed read leaves: a refusal of the daemon's is
/// [`Linked::Nothing`], anything else [`Linked::Unanswered`]. Logged by
/// status and code, or a fixed sentence: neither the message nor the error's
/// text, since a failed request's text can hold its address, which holds the
/// record's id.
fn failed(error: &LinkError) -> Linked {
    match error {
        LinkError::Client(ClientError::Api { status, code, .. }) => {
            tracing::debug!(status, %code, "the daemon refused a record's links");
            Linked::Nothing
        }
        other => {
            tracing::debug!(error = %other.logged(), "cannot read a record's links");
            Linked::Unanswered
        }
    }
}

/// The menu of several linked agents: one entry each, by name, in order.
fn agent_menu(
    mut menu: PopupMenu,
    entries: &[(AgentId, String)],
    pane: &WeakEntity<RecordPanel>,
) -> PopupMenu {
    for (id, text) in entries {
        let (id, pane) = (*id, pane.clone());
        menu = menu.item(menu_entry(open_agent_entry_id(id), text.clone()).on_click(
            move |_, _, cx| {
                let _ = pane.update(cx, |pane, cx| pane.open_linked_agent(id, cx));
            },
        ));
    }
    menu
}

/// The menu of several linked intents: one entry each, by title, in order.
fn intent_menu(
    mut menu: PopupMenu,
    entries: &[(IntentId, String)],
    pane: &WeakEntity<RecordPanel>,
) -> PopupMenu {
    for (id, text) in entries {
        let (id, pane) = (*id, pane.clone());
        menu = menu.item(menu_entry(open_intent_entry_id(id), text.clone()).on_click(
            move |_, _, cx| {
                let _ = pane.update(cx, |pane, cx| pane.open_linked_intent(id, cx));
            },
        ));
    }
    menu
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;

    use super::*;

    fn selected(id: &str, title: &str) -> SelectedRecord {
        SelectedRecord {
            tool_id: "github:pulls".into(),
            plugin_id: "github".into(),
            resource: "pull_request".into(),
            item: ResourceItem {
                id: id.into(),
                title: title.into(),
                url: None,
                updated_at: None,
                version: None,
                fields: serde_json::json!({}),
                synced_at: DateTime::UNIX_EPOCH,
            },
        }
    }

    fn field(key: &str) -> FieldInfo {
        FieldInfo {
            key: key.into(),
            label: key.into(),
            ty: "text".into(),
            role: None,
            sortable: false,
            filterable: false,
            values: Vec::new(),
            to: None,
            parent: false,
        }
    }

    fn asked_for(record: &SelectedRecord, fields: &[FieldInfo]) -> Asked {
        Asked {
            record: RecordKey::of(record),
            item: record.item.clone(),
            fields: fields.to_vec(),
            basis: link_basis(&[], &[]),
        }
    }

    // What the draw is given is `drawable_for`'s answer, the only road to the
    // kept links that `link_buttons` takes: a window test cannot reach it
    // (the pane's observers drop the links of another record before a frame),
    // so this pins what stands between a stale answer and the screen.
    #[test]
    fn what_is_drawn_is_only_what_was_asked_for_the_record_as_drawn() {
        let record = selected("octo/alpha#8", "Pull request 8");
        let fields = [field("author")];
        let agent = AgentId::new();
        let links = RecordLinks {
            agents: vec![agent],
            intents: Vec::new(),
        };
        let kept = Links {
            asked: asked_for(&record, &fields),
            answer: Linked::Found(links.clone()),
            before: None,
        };
        assert_eq!(kept.drawable_for(&record, &fields), Some(&links));
        assert_eq!(
            kept.drawable_for(&selected("octo/alpha#9", "Pull request 8"), &fields),
            None,
            "another record's answer is not drawn"
        );
        assert_eq!(
            kept.drawable_for(&selected("octo/alpha#8", "Renamed"), &fields),
            None,
            "nor another copy's"
        );
        assert_eq!(
            kept.drawable_for(&record, &[field("branch")]),
            None,
            "nor an answer for other fields"
        );
    }

    // The draw checks the answer on its own, whatever the pane kept: the
    // pane's observers keep the links before a frame, so only this check
    // stands between a stale answer and the screen if one is missed.
    #[test]
    fn the_draw_takes_only_the_record_the_copy_and_the_fields_asked_for() {
        let record = selected("octo/alpha#8", "Pull request 8");
        let fields = [field("author")];
        let asked = asked_for(&record, &fields);
        assert!(asked.is_for(&record, &fields));
        assert!(
            !asked.is_for(&selected("octo/alpha#9", "Pull request 8"), &fields),
            "another record"
        );
        assert!(
            !asked.is_for(&selected("octo/alpha#8", "Renamed"), &fields),
            "another copy of it"
        );
        assert!(
            !asked.is_for(&record, &[field("author"), field("branch")]),
            "other fields"
        );
    }
}
