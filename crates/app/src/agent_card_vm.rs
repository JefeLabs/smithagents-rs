//! The card that shows while the pointer rests on an agent in the agents
//! list, a row or a compact marker: what the agent works on and how it runs.
//! Derived without GPUI so it can be unit-tested.

use smithagents_core::agent::Agent;
use smithagents_core::intent::{AgentDefaults, Intent};

use crate::chat_vm::run_settings;
use crate::intent_vm::{body_text, plain_text};
use crate::view_models::{capitalized, state_kind, state_label};
use crate::workspace_vm::clean_line;

/// The detail that names the runtime the agent runs on.
pub const RUNTIME_LABEL: &str = "Runtime";
/// The detail that names the agent's program.
pub const PROGRAM_LABEL: &str = "Program";
/// The detail that names the model set for the program.
pub const MODEL_LABEL: &str = "Model";
/// The detail that names the thinking effort set for the program.
pub const THINKING_LABEL: &str = "Thinking";
/// The detail that says how the agent's work is kept apart, and its branch.
pub const FOLDER_LABEL: &str = "Folder";

/// What the card shows of an agent.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentCardVm {
    /// `"<name> · <state words>"` ([`state_label`]) when the heading is the
    /// intent's title: drawn first, so the state is said in words beside it.
    /// `None` when the heading is the agent's name.
    pub agent_line: Option<String>,
    /// The intent's title (cleaned as the row cleans it); the agent's name
    /// when there is no intent or its title is blank once cleaned, as the
    /// row has no title then.
    pub heading: String,
    /// The intent's description as plain text (`plain_text` of
    /// [`body_text`], then cleaned as the title). When it is blank: empty
    /// under the intent's title, whose agent line says the state (the view
    /// then draws no body); else the state's words.
    pub body: String,
    /// `(label, value)` in the order Runtime, Program, Model, Thinking,
    /// Folder; a row without a value is left out.
    pub details: Vec<(&'static str, String)>,
}

/// The heading and the body can be the intent's title and description, the
/// person's own words or the model's: both are shown as their length. The
/// details are shown by their labels only: the Folder value holds the
/// branch, `intent/<slug of the title>` for an intent's agent, and the
/// Runtime value can be an SSH destination.
impl std::fmt::Debug for AgentCardVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let labels: Vec<&str> = self.details.iter().map(|(label, _)| *label).collect();
        f.debug_struct("AgentCardVm")
            .field("agent_line", &self.agent_line)
            .field("heading_len", &self.heading.len())
            .field("body_len", &self.body.len())
            .field("details", &labels)
            .finish()
    }
}

/// The card of `agent`, started for `intent` when the app has it, running
/// on the runtime shown as `runtime_name`, with the program's model and
/// thinking from `defaults` as the chat's header reads them
/// ([`run_settings`]).
pub fn agent_card(
    agent: &Agent,
    intent: Option<&Intent>,
    runtime_name: &str,
    defaults: Option<&AgentDefaults>,
) -> AgentCardVm {
    let state = state_label(state_kind(agent.state));
    let shown = |text: &str| Some(clean_line(text)).filter(|text| !text.is_empty());
    let settings = run_settings(agent, defaults);
    let folder = {
        let word = capitalized(agent.isolation.word());
        match agent.branch.as_deref().and_then(shown) {
            Some(branch) => format!("{word} · {branch}"),
            None => word,
        }
    };
    let details = [
        (RUNTIME_LABEL, shown(runtime_name)),
        (PROGRAM_LABEL, Some(settings.program.to_owned())),
        (MODEL_LABEL, settings.model),
        (THINKING_LABEL, settings.effort.map(str::to_owned)),
        (FOLDER_LABEL, Some(folder)),
    ]
    .into_iter()
    .filter_map(|(label, value)| value.map(|value| (label, value)))
    .collect();
    let title = intent.and_then(|intent| shown(&intent.content.title));
    let description = intent.and_then(|intent| shown(&plain_text(body_text(intent))));
    match title {
        Some(title) => AgentCardVm {
            agent_line: Some(format!("{} · {state}", agent.name)),
            heading: title,
            body: description.unwrap_or_default(),
            details,
        },
        None => AgentCardVm {
            agent_line: None,
            heading: agent.name.clone(),
            body: description.unwrap_or_else(|| state.to_owned()),
            details,
        },
    }
}
