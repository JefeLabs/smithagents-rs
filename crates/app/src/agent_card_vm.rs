//! The card that shows while the pointer rests on an agent in the agents
//! list, a row or a compact marker: what the agent works on and how it runs.
//! Derived without GPUI so it can be unit-tested.

use smithagents_core::agent::Agent;
use smithagents_core::intent::{AgentDefaults, Intent};

use crate::chat_vm::run_settings;
use crate::intent_vm::body_text;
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
    /// `"<name> · <state words>"` ([`state_label`]) when the card has an
    /// intent: drawn first, so the state is said in words beside the title.
    /// `None` without one, when the heading and the body say both.
    pub agent_line: Option<String>,
    /// The intent's title (cleaned as the row cleans it), else the agent's
    /// name.
    pub heading: String,
    /// The intent's description ([`body_text`], cleaned to plain text), else
    /// the state's words.
    pub body: String,
    /// `(label, value)` in the order Runtime, Program, Model, Thinking,
    /// Folder; a row without a value is left out.
    pub details: Vec<(&'static str, String)>,
}

/// The heading and the body can be the intent's title and description, the
/// person's own words or the model's: both are shown as their length.
impl std::fmt::Debug for AgentCardVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentCardVm")
            .field("agent_line", &self.agent_line)
            .field("heading_len", &self.heading.len())
            .field("body_len", &self.body.len())
            .field("details", &self.details)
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
    AgentCardVm {
        agent_line: intent.map(|_| format!("{} · {state}", agent.name)),
        heading: intent
            .and_then(|intent| shown(&intent.content.title))
            .unwrap_or_else(|| agent.name.clone()),
        body: intent
            .and_then(|intent| shown(body_text(intent)))
            .unwrap_or_else(|| state.to_owned()),
        details,
    }
}
