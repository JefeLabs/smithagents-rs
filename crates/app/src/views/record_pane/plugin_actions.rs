//! The Record panel's plugin actions: the row under the host actions' row
//! with a button for each action of the record's plugin that applies to its
//! resource and takes no input ([`record_actions`]). A press hands the offer
//! its button was drawn for to the panel's [`ActionStarter`], which asks
//! first for a local action and starts a remote one's plan.
//! What each action offers is the module doc of [`super`].

use std::collections::HashMap;

use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, Disableable as _, Sizable as _};
use gpui_kit::{
    AnyElement, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::{record_action_id, RecordKey, RecordPanel, RECORD_PLUGIN_ACTIONS_ID};
use crate::actions_vm::{button_label, record_actions, Offer, OfferTarget};
use crate::shell_state::{SelectedRecord, ShellState};
use crate::views::action_start::ActionStarter;

/// The row of `record`'s plugin actions that take no input; `None` when
/// there is none. `focus` holds a focus handle for each action's button
/// (the kit gives the focus back to it when a question closes).
pub(super) fn row(
    state: &Entity<ShellState>,
    starter: &Entity<ActionStarter>,
    focus: &mut HashMap<String, FocusHandle>,
    record: &SelectedRecord,
    cx: &mut Context<RecordPanel>,
) -> Option<AnyElement> {
    let busy = starter.read(cx).busy();
    let offers: Vec<Offer> = {
        let state = state.read(cx);
        let plugin = state.model().plugins().plugin(&record.plugin_id)?;
        record_actions(plugin, &record.resource)
            .into_iter()
            .filter(|action| action.inputs.is_empty())
            .map(|action| Offer {
                plugin_id: plugin.id.clone(),
                action: action.clone(),
                resource: Some(record.resource.clone()),
                targets: vec![OfferTarget {
                    id: record.item.id.clone(),
                    title: record.item.title.clone(),
                }],
            })
            .collect()
    };
    focus.retain(|id, _| offers.iter().any(|offer| offer.action.id == *id));
    if offers.is_empty() {
        return None;
    }
    let buttons: Vec<AnyElement> = offers
        .into_iter()
        .map(|offer| {
            let handle = focus
                .entry(offer.action.id.clone())
                .or_insert_with(|| cx.focus_handle())
                .clone();
            let drawn = RecordKey::of(record);
            Button::new(record_action_id(&offer.action.id))
                .label(button_label(&offer.action))
                .outline()
                .small()
                .track_focus(&handle)
                .disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.press_plugin_action(&offer, &drawn, &handle, window, cx)
                }))
                .into_any_element()
        })
        .collect();
    Some(
        h_flex()
            .id(RECORD_PLUGIN_ACTIONS_ID)
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_2()
            .children(buttons)
            .into_any_element(),
    )
}

impl RecordPanel {
    /// A plugin action's button, drawn for `offer` and the record `drawn`,
    /// pressed: nothing unless the selected record is still that record and
    /// the plugin still declares that very action and offers it (a press
    /// never starts what the person did not see); otherwise the starter
    /// begins it, with the offer as it was drawn, whatever is selected by
    /// then. The focus goes to the button first, so a question gives it back.
    fn press_plugin_action(
        &mut self,
        offer: &Offer,
        drawn: &RecordKey,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let still = {
            let state = self.state.read(cx);
            state
                .selected_record()
                .is_some_and(|record| RecordKey::of(record) == *drawn)
                && state
                    .model()
                    .plugins()
                    .plugin(&offer.plugin_id)
                    .is_some_and(|plugin| {
                        record_actions(plugin, &drawn.resource)
                            .into_iter()
                            .any(|action| *action == offer.action)
                    })
        };
        if !still {
            tracing::debug!(
                "the record or its action changed since the button was drawn; nothing started"
            );
            return;
        }
        focus.focus(window, cx);
        let offer = offer.clone();
        self.starter
            .update(cx, |starter, cx| starter.begin(offer, window, cx));
    }
}
