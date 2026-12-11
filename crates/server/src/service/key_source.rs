//! The key-source notice: an Ask or Plan turn leaves out the person's own
//! Claude Code settings, so a key or key helper set there reaches Agent turns
//! only. Each turn's init line says where its key came from
//! ([`KeySource`]); the daemon keeps, in memory and by agent, the source of
//! the agent's last Agent turn, and an Ask or Plan turn that read another
//! source says so once in the chat, with
//! [`smithagents_core::agent::KEY_SOURCE_NOTICE`].
//!
//! - **Once for each pair.** Once the notice was said for a kept source and
//!   another, a later Ask or Plan turn under the same two says nothing. An
//!   Agent turn that reads another source keeps that one, and starts again;
//!   one that reads the kept source again keeps what was said.
//! - **Cleared** when the agent is closed, and when a turn runs under another
//!   program or another sign-in than the kept source's. After a clear, the
//!   next Agent turn keeps a source again.
//! - **The sign-in** is the names of its program's sign-in variables that the
//!   turn was given (a token, a key, the program's own folder), never a
//!   value: a change of the runtime's sign-in choice changes them.
//! - **A container's or a sandbox's turn** is never told here: it signs in
//!   inside its container or sandbox, where the person's own settings are
//!   not, so its readings say nothing of them and keep nothing.
//!
//! Kept limits:
//! - After a daemon restart nothing is kept, so an Ask or Plan turn before
//!   the agent's next Agent turn says nothing.
//! - A change that leaves the same names (another value in the same
//!   variable, or a sign-in on the machine itself changed outside the daemon)
//!   does not clear the kept source. The next Agent turn keeps what it reads.

use std::collections::HashMap;

use smithagents_core::agent::{AgentProgram, TurnMode};
use smithagents_core::ids::AgentId;

use crate::harness::KeySource;

/// What one turn ran under, as the notice compares it: its program, its mode
/// and the names of its program's sign-in variables it was given. Names only,
/// never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct KeyTurn {
    pub(super) program: AgentProgram,
    pub(super) mode: TurnMode,
    pub(super) sign_in: Vec<String>,
}

/// The key source each agent's Agent turns read.
#[derive(Debug, Default)]
pub(crate) struct KeySources {
    kept: HashMap<AgentId, Kept>,
}

#[derive(Debug)]
struct Kept {
    program: AgentProgram,
    sign_in: Vec<String>,
    source: KeySource,
    /// The other sources the notice was said for since `source` was kept.
    said: Vec<KeySource>,
}

impl KeySources {
    /// A turn of `agent` ended, having read `source` (`None`: no reading).
    /// Whether the turn says the notice.
    pub(super) fn turn_ended(
        &mut self,
        agent: AgentId,
        turn: &KeyTurn,
        source: Option<KeySource>,
    ) -> bool {
        // A kept source is the agent's under one program and one sign-in:
        // another of either clears it, whatever the turn read.
        if self
            .kept
            .get(&agent)
            .is_some_and(|kept| kept.program != turn.program || kept.sign_in != turn.sign_in)
        {
            self.kept.remove(&agent);
        }
        let Some(source) = source else {
            return false;
        };
        if turn.mode == TurnMode::Agent {
            if self
                .kept
                .get(&agent)
                .is_none_or(|kept| kept.source != source)
            {
                self.kept.insert(
                    agent,
                    Kept {
                        program: turn.program,
                        sign_in: turn.sign_in.clone(),
                        source,
                        said: Vec::new(),
                    },
                );
            }
            return false;
        }
        let Some(kept) = self.kept.get_mut(&agent) else {
            return false;
        };
        if kept.source == source || kept.said.contains(&source) {
            return false;
        }
        kept.said.push(source);
        true
    }

    /// The agent is gone: its kept source with it.
    pub(super) fn forget(&mut self, agent: AgentId) {
        self.kept.remove(&agent);
    }

    /// Whether a source of `agent`'s is kept.
    #[cfg(test)]
    pub(super) fn is_kept(&self, agent: AgentId) -> bool {
        self.kept.contains_key(&agent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: AgentProgram = AgentProgram::ClaudeCode;
    const HELPER: Option<KeySource> = Some(KeySource::ApiKeyHelper);
    const NONE: Option<KeySource> = Some(KeySource::None);
    const API_KEY: Option<KeySource> = Some(KeySource::AnthropicApiKey);

    fn turn(mode: TurnMode) -> KeyTurn {
        KeyTurn {
            program: CLAUDE,
            mode,
            sign_in: Vec::new(),
        }
    }

    #[test]
    fn an_ask_or_plan_turn_under_another_source_says_so_once_for_each_source() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(
            sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "another source than the Agent turn's"
        );
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "the same pair is said once"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Plan), NONE));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), HELPER),
            "the Agent turn's own source"
        );
        assert!(
            sources.turn_ended(agent, &turn(TurnMode::Plan), API_KEY),
            "a pair not said yet"
        );
    }

    #[test]
    fn no_kept_source_or_no_reading_says_nothing() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Plan), NONE),
            "no Agent turn before it"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), None));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "an Agent turn that read nothing keeps nothing"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), None),
            "an Ask turn that read nothing"
        );
        let other = AgentId::new();
        assert!(
            !sources.turn_ended(other, &turn(TurnMode::Ask), NONE),
            "another agent's Agent turn is not this one's"
        );
        assert!(
            sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "the agent's own is kept through all of these"
        );
    }

    #[test]
    fn a_new_kept_source_starts_again_and_the_same_one_does_not() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(sources.turn_ended(agent, &turn(TurnMode::Ask), NONE));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER),
            "an Agent turn says nothing"
        );
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "the same kept source keeps what was said"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), API_KEY));
        assert!(
            sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "a new kept source starts again"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Ask), API_KEY));
    }

    #[test]
    fn a_change_of_program_or_sign_in_clears_the_kept_source() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        let other_program = KeyTurn {
            program: AgentProgram::Agy,
            ..turn(TurnMode::Ask)
        };
        assert!(!sources.turn_ended(agent, &other_program, NONE));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "the program's change cleared it"
        );
        // After a clear, the next Agent turn keeps a source again.
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        let given_a_token = KeyTurn {
            sign_in: vec!["EXAMPLE_TOKEN".into()],
            ..turn(TurnMode::Ask)
        };
        assert!(!sources.turn_ended(agent, &given_a_token, NONE));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "the sign-in's change cleared it"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(sources.turn_ended(agent, &turn(TurnMode::Ask), NONE));
    }

    #[test]
    fn a_removed_agent_s_source_is_forgotten() {
        let mut sources = KeySources::default();
        let (removed, kept) = (AgentId::new(), AgentId::new());
        assert!(!sources.turn_ended(removed, &turn(TurnMode::Agent), HELPER));
        assert!(!sources.turn_ended(kept, &turn(TurnMode::Agent), HELPER));
        sources.forget(removed);
        assert!(
            !sources.turn_ended(removed, &turn(TurnMode::Ask), NONE),
            "a removed agent's source is forgotten"
        );
        assert!(
            sources.turn_ended(kept, &turn(TurnMode::Ask), NONE),
            "another agent's is kept"
        );
        assert_eq!(sources.kept.len(), 1, "nothing is kept of a removed agent");
    }
}
