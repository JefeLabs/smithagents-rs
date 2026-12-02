//! What a plugin's actions offer, and what is said before one starts.
//!
//! A plugin declares actions ([`ActionInfo`]); each applies to one record
//! (scope `row`), to a selection of records (`selection`), to a resource as
//! a whole (`resource`), or to none (the plugin's own). Nothing is offered
//! unless the plugin is ready, the action's effect is one the app knows
//! (`remote`, `local`) and so is its scope: an action the app cannot place
//! is not drawn, never guessed at.
//!
//! An [`Offer`] is a press as its button was drawn: the action, and the
//! records it applies to, so that whatever is selected by the time the
//! person answers, the start names what the button was drawn for. The words
//! that name what a local action will do before it runs are in this file
//! ([`local_question`], [`local_runs_text`]); a remote action says nothing
//! before it starts, because its start only plans and its sheet is the
//! decision. An action with inputs asks through a form, whose texts
//! ([`form_subtitle`], [`REMOTE_FORM_NOTE`]) are here too.
//!
//! GPUI-free.

use smithagents_core::action::{ActionInfo, ActionRun, StartRunsRequest, MAX_LINE_CHARS};
use smithagents_core::plugin::{PluginState, PluginStatus};

use crate::action_runs::ActionRunsModel;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS};

/// The most records one selection holds: the daemon's bound.
pub const MAX_SELECTION: usize = 50;
/// The most records a question names by their titles; the rest are counted.
pub const MAX_NAMED_RECORDS: usize = 5;

/// The question's confirm button, and a form's submit button for a local
/// action.
pub const RUN_LABEL: &str = "Run";

/// What a start that got no answer says. The daemon may have started the
/// runs, and a local one may have run.
pub const START_SILENT_TEXT: &str = "The daemon did not answer in time. The runs may still have been started, and a local one may have run: look in Changes before you start this again.";

/// A record a press applies to, as drawn: its id and its title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferTarget {
    pub id: String,
    pub title: String,
}

/// A press as its button was drawn: the action, and what it applies to.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub plugin_id: String,
    pub action: ActionInfo,
    pub resource: Option<String>,
    pub targets: Vec<OfferTarget>,
}

/// Whether the app offers `action` of `plugin` at all: the plugin is ready,
/// and the effect and the scope (when it has one) are words the app knows.
fn offered(plugin: &PluginStatus, action: &ActionInfo) -> bool {
    if !matches!(plugin.state, PluginState::Ready) {
        return false;
    }
    if !matches!(action.effect.as_str(), "remote" | "local") {
        return false;
    }
    action
        .applies_to
        .as_ref()
        .is_none_or(|applies| matches!(applies.scope.as_str(), "row" | "selection" | "resource"))
}

/// The offered actions of `plugin` of one of `scopes` that apply to
/// `resource`, in the manifest's order.
fn of_scopes<'p>(plugin: &'p PluginStatus, resource: &str, scopes: &[&str]) -> Vec<&'p ActionInfo> {
    plugin
        .actions
        .iter()
        .filter(|action| offered(plugin, action))
        .filter(|action| {
            action.applies_to.as_ref().is_some_and(|applies| {
                scopes.contains(&applies.scope.as_str())
                    && applies.resources.iter().any(|kind| kind == resource)
            })
        })
        .collect()
}

/// The actions a record of `resource` offers on its detail: scope `row` or
/// `selection` (a selection of one), in the manifest's order.
pub fn record_actions<'p>(plugin: &'p PluginStatus, resource: &str) -> Vec<&'p ActionInfo> {
    of_scopes(plugin, resource, &["row", "selection"])
}

/// The actions a selection of records of `resource` offers: scope
/// `selection`, in the manifest's order.
pub fn selection_actions<'p>(plugin: &'p PluginStatus, resource: &str) -> Vec<&'p ActionInfo> {
    of_scopes(plugin, resource, &["selection"])
}

/// The actions a tool's toolbar offers for its view's `resource`: those of
/// scope `resource`, then the plugin's own (they apply to nothing), each
/// group in the manifest's order.
pub fn toolbar_actions<'p>(plugin: &'p PluginStatus, resource: &str) -> Vec<&'p ActionInfo> {
    let mut actions = of_scopes(plugin, resource, &["resource"]);
    actions.extend(
        plugin
            .actions
            .iter()
            .filter(|action| offered(plugin, action) && action.applies_to.is_none()),
    );
    actions
}

/// Whether each run of `action` waits for an approval; the other effect is
/// `local`, which the daemon approves in the moment it is proposed.
pub fn is_remote(action: &ActionInfo) -> bool {
    action.effect == "remote"
}

/// The button's label: the action's label as one line of at most 128
/// characters (its id when nothing is left), then `…`: every action opens
/// something first, a sheet, a form or a question.
pub fn button_label(action: &ActionInfo) -> String {
    format!("{}…", action_name(action))
}

/// The action's label as one clean line of at most 128 characters, its id
/// when nothing is left.
pub fn action_name(action: &ActionInfo) -> String {
    match shown_text(&action.label, MAX_SHOWN_LABEL_CHARS) {
        label if label.is_empty() => shown_text(&action.id, MAX_SHOWN_LABEL_CHARS),
        label => label,
    }
}

/// What a start sends for `offer`: its resource, its records' ids in order,
/// and `inputs` as given.
pub fn start_request(offer: &Offer, inputs: serde_json::Value) -> StartRunsRequest {
    StartRunsRequest {
        resource: offer.resource.clone(),
        targets: offer
            .targets
            .iter()
            .map(|target| target.id.clone())
            .collect(),
        inputs,
    }
}

/// The runs the model holds that are open for `offer`'s action on each of
/// its records (one search with no record for an action on none), in the
/// order of the records.
pub fn open_runs<'m>(offer: &Offer, runs: &'m ActionRunsModel) -> Vec<&'m ActionRun> {
    let resource = offer.resource.as_deref();
    let find =
        |target: Option<&str>| runs.open_run(&offer.plugin_id, &offer.action.id, resource, target);
    if offer.targets.is_empty() {
        return find(None).into_iter().collect();
    }
    offer
        .targets
        .iter()
        .filter_map(|target| find(Some(&target.id)))
        .collect()
}

/// A record's title as one clean line of at most 200 characters, its id
/// when nothing is left.
fn target_name(target: &OfferTarget) -> String {
    match shown_text(&target.title, MAX_LINE_CHARS) {
        title if title.is_empty() => shown_text(&target.id, MAX_LINE_CHARS),
        title => title,
    }
}

/// Names the records of `offer`: none for no record; the titles joined by
/// `, ` up to five; more than five: the first five and ` and <n> more`.
pub fn records_text(offer: &Offer) -> Option<String> {
    if offer.targets.is_empty() {
        return None;
    }
    let named: Vec<String> = offer
        .targets
        .iter()
        .take(MAX_NAMED_RECORDS)
        .map(target_name)
        .collect();
    let mut text = named.join(", ");
    let more = offer.targets.len().saturating_sub(MAX_NAMED_RECORDS);
    if more > 0 {
        text.push_str(&format!(" and {more} more"));
    }
    Some(text)
}

/// What a local action's start does, said before it: the daemon of the
/// shown runtime runs the plugin's command on its own machine, and the
/// command line is in Changes once the run exists.
pub fn local_runs_text(runtime: &str) -> String {
    format!(
        "The daemon on {runtime} runs the plugin's command there; the command line it ran is shown in Changes."
    )
}

/// The question a local action asks first: the action, the plugin, the
/// records, then [`local_runs_text`].
pub fn local_question(offer: &Offer, plugin_name: &str, runtime: &str) -> String {
    let label = action_name(&offer.action);
    let runs = local_runs_text(runtime);
    match records_text(offer) {
        Some(records) => format!("{label} of {plugin_name}, on {records}. {runs}"),
        None => format!("{label} of {plugin_name}. {runs}"),
    }
}

/// The question's title.
pub fn local_question_title(label: &str) -> String {
    format!("Run {label}?")
}

/// What a remote action's form says under its subtitle: submitting only
/// plans, and the next step is the decision.
pub const REMOTE_FORM_NOTE: &str =
    "Nothing is changed yet: the next step shows the plan for you to approve.";

/// A remote action's form button.
pub const REVIEW_PLAN_LABEL: &str = "Review plan…";

/// A form's button that closes it.
pub const FORM_CANCEL_LABEL: &str = "Cancel";

/// A form's subtitle: the plugin and the records, `<plugin> · <records>`;
/// the plugin alone when the action applies to no record.
pub fn form_subtitle(offer: &Offer, plugin_name: &str) -> String {
    match records_text(offer) {
        Some(records) => format!("{plugin_name} · {records}"),
        None => plugin_name.to_owned(),
    }
}

/// The title of the notification of a start that failed.
pub fn start_failed_title(label: &str) -> String {
    format!("Could not start {label}")
}

/// What is said when `open` of the records already have a run of the
/// action that has not ended: the daemon would refuse the start whole.
pub fn in_progress_text(open: usize) -> String {
    format!(
        "A run of this action on {open} of these records has not ended. Open Changes to approve or cancel it first."
    )
}

/// What the selection bar says of the records marked: how many, and at the
/// most, that the most one action takes is reached.
pub fn selection_count_text(marked: usize) -> String {
    if marked >= MAX_SELECTION {
        format!("{marked} selected, the most one action takes")
    } else {
        format!("{marked} selected")
    }
}

/// What is said when a mark would make a selection of more than
/// [`MAX_SELECTION`] records.
pub const SELECTION_FULL_TEXT: &str =
    "An action takes at most 50 records. Clear some to select another.";

/// The selection bar's button that unmarks every record.
pub const CLEAR_LABEL: &str = "Clear";

/// The notification that a local action's runs started.
pub fn started_text(label: &str) -> String {
    format!("{label} started")
}
