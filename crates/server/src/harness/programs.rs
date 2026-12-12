//! The daemon's harness: each request goes to the adapter of its program,
//! which runs the file [`ProgramService::runnable`] names.
//!
//! A program that cannot run (missing, too old, turned off, guarded, not yet
//! supported) fails the request with [`HarnessError::ProgramUnavailable`]
//! before anything starts; its sentence is the program state's own. Before
//! that, a turn in a mode its program has no line for, or one a Strands Box
//! cannot hold, fails with [`HarnessError::ModeRefused`].

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use futures::stream::BoxStream;
use smithagents_core::agent::{
    is_model_name, AgentProgram, TurnMode, MODE_UNAVAILABLE, MODE_UNSUPPORTED,
};
use smithagents_core::sandbox::SandboxKind;

use super::claude::ClaudeCodeHarness;
use super::{
    Harness, HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnPlace,
    TurnRequest,
};
use crate::programs::{ProgramRun, ProgramService, Unusable};
use crate::tasks::TaskScope;

/// The daemon's harness: each request to the adapter of its `program`, which
/// runs the file `runnable` names.
#[derive(Clone)]
pub struct Programs {
    service: ProgramService,
    tasks: TaskScope,
    /// The model warnings this harness gave (its own, not the process's).
    notes: Arc<ModelNotes>,
}

impl Programs {
    pub fn new(service: ProgramService, tasks: TaskScope) -> Programs {
        Programs {
            service,
            tasks,
            notes: Arc::default(),
        }
    }

    /// A turn that runs the program somewhere else, in a container or in a
    /// sandbox that brings its own: the program's binding (no file of this
    /// computer, nothing checked) says whether it may run; the engine or the
    /// sandbox runs it. A file that is not found is theirs, so no program is
    /// looked for again.
    async fn run_bound_turn(
        &self,
        mut req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        let binding = self.service.binding(req.program).map_err(|unusable| {
            HarnessError::ProgramUnavailable {
                program: unusable.program(),
                sentence: unusable.for_message(),
            }
        })?;
        req.model = read_model(
            req.model.take().or_else(|| binding.default_model.clone()),
            "a turn",
            &self.notes,
        );
        match binding.program {
            AgentProgram::ClaudeCode => {
                ClaudeCodeHarness::for_binding(&binding).run_turn(req).await
            }
            program => Err(unsupported(program, |u| u.for_message())),
        }
    }

    /// What a run of `program` runs, or why it does not.
    async fn runnable(&self, program: AgentProgram) -> Result<ProgramRun, Unusable> {
        self.service.runnable(program).await
    }
}

/// Model warnings already given, as hashes of `(what, model)`: at most 64,
/// then emptied. One for each owner (a harness, an agent service, an intent
/// service), so one daemon's warning never silences another's in the same
/// process; an owner that is `Clone` holds it in an `Arc`.
#[derive(Debug, Default)]
pub struct ModelNotes {
    seen: Mutex<HashSet<u64>>,
}

impl ModelNotes {
    /// Whether this is the first reading of `model` for `what` since the
    /// table was last emptied; it is noted. The lock is never held across an
    /// await.
    fn first(&self, what: &str, model: &str) -> bool {
        let mut hasher = DefaultHasher::new();
        (what, model).hash(&mut hasher);
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.len() >= 64 {
            seen.clear();
        }
        seen.insert(hasher.finish())
    }
}

/// `model` as a run may be given it: only a model name ([`is_model_name`]).
/// A stored model can be any text, so one that is not is no model at all, and
/// is logged by its kind alone, never its value. `what` says whose request.
///
/// The line is a `warn` the first time this text is seen for `what`, and a
/// `debug` after, so a stored value that stays does not warn at every turn;
/// a different one warns again. Only a hash of the text is kept, never the
/// text, and the table is emptied when it holds 64.
pub(crate) fn read_model(model: Option<String>, what: &str, notes: &ModelNotes) -> Option<String> {
    let model = model?;
    if is_model_name(&model) {
        return Some(model);
    }
    if notes.first(what, &model) {
        tracing::warn!("a model that is not a model name was left out of {what}'s request");
    } else {
        tracing::debug!("a model that is not a model name was left out of {what}'s request");
    }
    None
}

#[async_trait]
impl Harness for Programs {
    async fn run_turn(
        &self,
        mut req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        // A mode the turn cannot run in is refused first: no program is
        // looked for and nothing starts.
        let sandbox = match &req.place {
            TurnPlace::Sandboxed(run) => Some(run.agent.kind),
            TurnPlace::Container(_) | TurnPlace::Host => None,
        };
        if let Some(sentence) = mode_refusal(req.program, req.mode, sandbox) {
            return Err(HarnessError::ModeRefused { sentence });
        }
        let bound = match &req.place {
            TurnPlace::Container(_) => true,
            TurnPlace::Sandboxed(run) => run.agent.kind.runs_its_own_program(),
            TurnPlace::Host => false,
        };
        if bound {
            return self.run_bound_turn(req).await;
        }
        let run = self.runnable(req.program).await.map_err(|unusable| {
            HarnessError::ProgramUnavailable {
                program: unusable.program(),
                sentence: unusable.for_message(),
            }
        })?;
        // A request that names no model gets the provider's own, if it has
        // one; either is read as a model name alone.
        req.model = read_model(
            req.model.take().or_else(|| run.default_model.clone()),
            "a turn",
            &self.notes,
        );
        // A sandboxed turn's file is the tool's, never the program's.
        let sandboxed = matches!(req.place, TurnPlace::Sandboxed(_));
        let started = match run.program {
            AgentProgram::ClaudeCode => ClaudeCodeHarness::from_run(&run).run_turn(req).await,
            program => Err(unsupported(program, |u| u.for_message())),
        };
        // The file the check found is not there: the turn fails at once, and
        // the program is checked again in the background.
        if let Err(HarnessError::Spawn(e)) = &started {
            if e.kind() == std::io::ErrorKind::NotFound && !sandboxed {
                let (service, program, file) =
                    (self.service.clone(), run.program, run.file.clone());
                self.tasks
                    .spawn(async move { service.found_nothing(program, &file).await });
            }
        }
        started
    }

    async fn run_structured(
        &self,
        mut req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        let run = self.runnable(req.program).await.map_err(|unusable| {
            HarnessError::ProgramUnavailable {
                program: unusable.program(),
                sentence: unusable.for_polish(),
            }
        })?;
        req.model = read_model(
            req.model.take().or_else(|| run.default_model.clone()),
            "a polish pass",
            &self.notes,
        );
        match run.program {
            AgentProgram::ClaudeCode => ClaudeCodeHarness::from_run(&run).run_structured(req).await,
            program => Err(unsupported(program, |u| u.for_polish())),
        }
    }
}

/// Whether the arms of `run_turn` and `run_structured` run `program`. No
/// wildcard: a program added to the enum is decided here, and a test holds
/// this equal to [`can_run`](crate::programs::can_run).
fn has_adapter(program: AgentProgram) -> bool {
    match program {
        AgentProgram::ClaudeCode => true,
        AgentProgram::Agy | AgentProgram::Codex => false,
    }
}

/// The sentence a turn is refused with before anything runs: a program with
/// no line for the mode (any but Claude Code, for Ask and Plan), then Ask or
/// Plan in a Strands Box.
fn mode_refusal(
    program: AgentProgram,
    mode: TurnMode,
    sandbox: Option<SandboxKind>,
) -> Option<&'static str> {
    if mode == TurnMode::Agent {
        return None;
    }
    // No wildcard: a program added to the enum is decided here.
    let has_the_line = match program {
        AgentProgram::ClaudeCode => true,
        AgentProgram::Agy | AgentProgram::Codex => false,
    };
    if !has_the_line {
        return Some(MODE_UNSUPPORTED);
    }
    (sandbox == Some(SandboxKind::StrandsBox)).then_some(MODE_UNAVAILABLE)
}

/// A program `runnable` let through that this build has no adapter for
/// (`can_run` and this match agree, so none today).
fn unsupported(program: AgentProgram, sentence: fn(&Unusable) -> String) -> HarnessError {
    debug_assert!(
        !has_adapter(program),
        "an adapter exists for {program:?} but no arm runs it"
    );
    let unusable = Unusable::Unsupported { program };
    HarnessError::ProgramUnavailable {
        program,
        sentence: sentence(&unusable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn can_run_and_the_adapters_agree() {
        for program in AgentProgram::ALL {
            assert_eq!(
                has_adapter(program),
                crate::programs::can_run(program),
                "{program:?}: `can_run` and the adapter arms must name the same programs"
            );
        }
    }

    #[test]
    fn no_program_but_claude_code_runs_ask_or_plan() {
        use AgentProgram::{Agy, ClaudeCode, Codex};
        assert_eq!(
            mode_refusal(Agy, TurnMode::Ask, None),
            Some(MODE_UNSUPPORTED)
        );
        assert_eq!(
            mode_refusal(Codex, TurnMode::Plan, None),
            Some(MODE_UNSUPPORTED)
        );
        assert_eq!(mode_refusal(Agy, TurnMode::Agent, None), None);
        assert_eq!(mode_refusal(ClaudeCode, TurnMode::Ask, None), None);
    }

    #[test]
    fn ask_and_plan_never_run_in_a_strands_box() {
        use AgentProgram::ClaudeCode;
        use SandboxKind::{DockerSandboxes, StrandsBox};
        assert_eq!(
            mode_refusal(ClaudeCode, TurnMode::Plan, Some(StrandsBox)),
            Some(MODE_UNAVAILABLE)
        );
        assert_eq!(
            mode_refusal(ClaudeCode, TurnMode::Agent, Some(StrandsBox)),
            None
        );
        assert_eq!(
            mode_refusal(ClaudeCode, TurnMode::Ask, Some(DockerSandboxes)),
            None
        );
    }

    #[test]
    fn only_a_model_name_is_read_as_a_model() {
        let notes = ModelNotes::default();
        assert_eq!(
            read_model(Some("example-model".into()), "a turn", &notes).as_deref(),
            Some("example-model")
        );
        assert_eq!(read_model(None, "a turn", &notes), None);
        for bad in ["-p rm", "opus plan", "-x", "", "a\nb"] {
            assert_eq!(
                read_model(Some(bad.into()), "a polish pass", &notes),
                None,
                "{bad:?}"
            );
        }
    }

    /// The lines of `log` that warn of a model left out of a turn's request.
    fn warned(log: &crate::test_log::Log) -> usize {
        log.lines("a model that is not a model name was left out of a turn's request")
            .iter()
            .filter(|line| line.contains("WARN"))
            .count()
    }

    #[test]
    fn one_daemons_model_warning_does_not_silence_anothers() {
        let (log, _capturing) = crate::test_log::Log::capture();
        let (one, another) = (ModelNotes::default(), ModelNotes::default());
        // Each owner warns for its first reading of the text, then not.
        for notes in [&one, &one, &another, &another] {
            assert_eq!(read_model(Some("-p rm".into()), "a turn", notes), None);
        }
        assert_eq!(warned(&log), 2, "one warning for each owner");
        // A third owner, in the same process, warns again; the first, which
        // has seen the text, does not.
        read_model(Some("-p rm".into()), "a turn", &ModelNotes::default());
        assert_eq!(warned(&log), 3);
        read_model(Some("-p rm".into()), "a turn", &one);
        assert_eq!(warned(&log), 3);
        // A different text warns again for the owner that has seen this one.
        read_model(Some("opus plan".into()), "a turn", &one);
        assert_eq!(warned(&log), 4);
    }

    #[test]
    fn the_table_is_emptied_at_64() {
        let (log, _capturing) = crate::test_log::Log::capture();
        let notes = ModelNotes::default();
        let read = |n: u32| read_model(Some(format!("bad {n}")), "a turn", &notes);
        for n in 0..65 {
            read(n);
        }
        assert_eq!(warned(&log), 65, "each text warned once");
        // The 65th reading emptied the table before it was kept: the first
        // text is new again, the last is not.
        read(64);
        assert_eq!(warned(&log), 65);
        read(0);
        assert_eq!(warned(&log), 66);
    }
}
