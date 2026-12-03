//! The daemon's harness: each request goes to the adapter of its program,
//! which runs the file [`ProgramService::runnable`] names.
//!
//! A program that cannot run (missing, too old, turned off, guarded, not yet
//! supported) fails the request with [`HarnessError::ProgramUnavailable`]
//! before anything starts; its sentence is the program state's own.

use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use futures::stream::BoxStream;
use smithagents_core::agent::{is_model_name, AgentProgram};

use super::claude::ClaudeCodeHarness;
use super::{
    Harness, HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnRequest,
};
use crate::programs::{ProgramRun, ProgramService, Unusable};

/// The daemon's harness: each request to the adapter of its `program`, which
/// runs the file `runnable` names.
#[derive(Clone, Default)]
pub struct Programs {
    /// Set once, after the plugins start ([`Programs::connect`]).
    service: Arc<OnceLock<ProgramService>>,
}

impl Programs {
    /// A harness that is not yet given the program status: every run answers
    /// that this daemon cannot run its program yet.
    pub fn new() -> Programs {
        Programs::default()
    }

    /// Gives the harness the program status; the first call wins.
    pub fn connect(&self, service: ProgramService) {
        let _ = self.service.set(service);
    }

    /// What a run of `program` runs, or why it does not.
    async fn runnable(&self, program: AgentProgram) -> Result<ProgramRun, Unusable> {
        match self.service.get() {
            Some(service) => service.runnable(program).await,
            // A run before the connection: this daemon cannot run it (yet).
            None => Err(Unusable::Unsupported { program }),
        }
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
pub(crate) fn read_model(model: Option<String>, what: &str) -> Option<String> {
    use std::collections::HashSet;
    use std::hash::{Hash, Hasher};
    use std::sync::Mutex;

    static SEEN: Mutex<Option<HashSet<u64>>> = Mutex::new(None);

    let model = model?;
    if is_model_name(&model) {
        return Some(model);
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (what, &model).hash(&mut hasher);
    let first = {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        let seen = seen.get_or_insert_with(HashSet::new);
        if seen.len() >= 64 {
            seen.clear();
        }
        seen.insert(hasher.finish())
    };
    if first {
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
        );
        let started = match run.program {
            AgentProgram::ClaudeCode => ClaudeCodeHarness::from_run(&run).run_turn(req).await,
            program => Err(unsupported(program, |u| u.for_message())),
        };
        // The file the check found is not there: the turn fails at once, and
        // the program is checked again in the background.
        if let Err(HarnessError::Spawn(e)) = &started {
            if e.kind() == std::io::ErrorKind::NotFound {
                if let Some(service) = self.service.get() {
                    let (service, program, file) = (service.clone(), run.program, run.file.clone());
                    tokio::spawn(async move { service.found_nothing(program, &file).await });
                }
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
    fn only_a_model_name_is_read_as_a_model() {
        assert_eq!(
            read_model(Some("example-model".into()), "a turn").as_deref(),
            Some("example-model")
        );
        assert_eq!(read_model(None, "a turn"), None);
        for bad in ["-p rm", "opus plan", "-x", "", "a\nb"] {
            assert_eq!(
                read_model(Some(bad.into()), "a polish pass"),
                None,
                "{bad:?}"
            );
        }
    }
}
