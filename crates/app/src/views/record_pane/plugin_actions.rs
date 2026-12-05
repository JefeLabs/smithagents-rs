//! The Record panel's plugin actions: the row under the host actions' row
//! with a button for each action of the record's plugin that applies to its
//! resource ([`record_actions`]), those that take inputs too. A press hands
//! the offer its button was drawn for to the panel's [`ActionStarter`], which
//! opens a form for an action with inputs, asks first for a local action
//! with none and starts a remote one's plan.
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
use crate::shell_state::{PluginsState, SelectedRecord};
use crate::views::action_start::ActionStarter;

/// Synchronizes `focus` handles for `action_ids` outside `render()`.
pub(super) fn sync_action_focus(
    action_ids: &[String],
    focus: &mut HashMap<String, FocusHandle>,
    cx: &mut gpui_kit::App,
) {
    for id in action_ids {
        focus.entry(id.clone()).or_insert_with(|| cx.focus_handle());
    }
    focus.retain(|id, _| action_ids.iter().any(|candidate| candidate == id));
}

/// The row of `record`'s plugin actions; `None` when there is none.
/// Pure read over pre-populated `focus` handles.
pub(super) fn row(
    plugins: &Entity<PluginsState>,
    starter: &Entity<ActionStarter>,
    focus: &HashMap<String, FocusHandle>,
    record: &SelectedRecord,
    cx: &Context<RecordPanel>,
) -> Option<AnyElement> {
    let busy = starter.read(cx).busy();
    let offers: Vec<Offer> = {
        let plugins_ref = plugins.read(cx);
        let plugin = plugins_ref.plugins().plugin(&record.plugin_id)?;
        record_actions(plugin, &record.resource)
            .into_iter()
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
    if offers.is_empty() {
        return None;
    }
    let buttons: Vec<AnyElement> = offers
        .into_iter()
        .filter_map(|offer| {
            let handle = focus.get(&offer.action.id)?.clone();
            let drawn = RecordKey::of(record);
            Some(
                Button::new(record_action_id(&offer.action.id))
                    .label(button_label(&offer.action))
                    .outline()
                    .small()
                    .track_focus(&handle)
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.press_plugin_action(&offer, &drawn, &handle, window, cx)
                    }))
                    .into_any_element(),
            )
        })
        .collect();
    if buttons.is_empty() {
        return None;
    }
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
    fn press_plugin_action(
        &mut self,
        offer: &Offer,
        drawn: &RecordKey,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let still = {
            let plugins = self.services.plugins.read(cx);
            plugins
                .selected_record()
                .is_some_and(|record| RecordKey::of(record) == *drawn)
                && plugins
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
