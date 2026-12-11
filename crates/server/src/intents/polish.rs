use super::*;

impl IntentService {
    /// Runs one pass to its end: its result, or `Failed` on an error or a
    /// panic. The guard covers every other way out (task cancelled, a panic
    /// while recording the failure).
    ///
    /// A failure is logged as [`PassFailure::logged`] gives it, masked for
    /// the log by the pass's own masker once its environment is resolved
    /// (what the harness or the model wrote can hold a value, and an error
    /// that quotes the masked answer a variable's mark). A panic is logged
    /// as a fixed text: its message can hold anything the pass held.
    pub(super) async fn polish_job(self, id: IntentId, pass: u8) {
        let guard = PolishGuard {
            svc: Some(self.clone()),
            id,
            pass,
        };
        let mut masker = None;
        // The pass's program, set once the pass has read the agent defaults;
        // a failure before that names the default program.
        let mut program = AgentProgram::default();
        let failed = tokio::select! {
            () = self.inner.tasks.cancelled() => {
                tracing::info!(intent_id = %id, pass, "polish pass cancelled for shutdown");
                Some(stopped_message(pass))
            }
            outcome = AssertUnwindSafe(self.run_pass(id, pass, &mut masker, &mut program))
                .catch_unwind() =>
            {
                match outcome {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => {
                        let logged = match &masker {
                            Some(masker) => masker.mask_for_log(&e.logged()),
                            None => e.logged().into_owned(),
                        };
                        tracing::warn!(intent_id = %id, pass, "polish pass failed: {logged}");
                        Some(e.user_message(pass, program))
                    }
                    Err(_panic) => {
                        tracing::error!(intent_id = %id, pass, "polish pass panicked");
                        Some(stopped_message(pass))
                    }
                }
            }
        };
        if let Some(message) = failed {
            self.fail_polish(id, pass, message).await;
        }
        guard.disarm();
    }

    /// Runs `pass`, leaving in `masker` the masker of its environment once
    /// that is resolved, and in `program` the program it runs under once
    /// the agent defaults are read.
    pub(super) async fn run_pass(
        &self,
        id: IntentId,
        pass: u8,
        masker: &mut Option<Masker>,
        program: &mut AgentProgram,
    ) -> Result<(), PassFailure> {
        if pass == 2 {
            self.run_pass2(id, masker, program).await
        } else {
            self.run_pass1(id, masker, program).await
        }
    }

    /// The program a pass runs under, with its model and effort, read from
    /// the agent defaults as the pass starts (so a change reaches the next
    /// pass). `SMITHAGENTS_POLISH_MODEL` wins for Claude Code only. A model
    /// that is not a model name is no model, logged by its kind alone.
    pub(super) async fn pass_program(
        &self,
    ) -> Result<(AgentProgram, Option<String>, Option<Effort>), PassFailure> {
        let defaults = self.inner.store.agent_defaults().await?;
        let program = defaults.program;
        let settings = defaults.programs.of(program);
        let model = match program {
            AgentProgram::ClaudeCode => self.polish_model().or_else(|| settings.model.clone()),
            _ => settings.model.clone(),
        };
        let model =
            crate::harness::programs::read_model(model, "a polish pass", &self.inner.model_notes);
        Ok((program, model, settings.effort))
    }

    /// Whether a pass may start under `program` now: a held program starts
    /// nothing and the pass fails with the hold's sentence, to be retried
    /// once the hold is lifted. A probing program lets the pass through (it
    /// is a probe too). With no program status connected nothing is held.
    pub(super) fn pass_admitted(&self, program: AgentProgram) -> Result<(), PassFailure> {
        let Some(programs) = self.inner.agents.programs() else {
            return Ok(());
        };
        match programs.admit(program, Use::Polish) {
            Ok(_) => Ok(()),
            Err(refused) => Err(PassFailure::Held(refusal_sentence(program, refused))),
        }
    }

    /// The agent's environment for one pass under `program`, asked for again
    /// for each.
    pub(super) async fn pass_env(&self, program: AgentProgram) -> Result<AgentEnv, PassFailure> {
        self.inner
            .agents
            .agent_env(program)
            .await
            .map_err(|e| match e {
                ServiceError::AgentEnvUnresolved(sentence) => PassFailure::AgentEnv(sentence),
                // A hold the source made while it resolved (a sign-in that is
                // gone): the pass fails held, as `pass_admitted` does.
                ServiceError::ProgramHeld(sentence) => PassFailure::Held(sentence),
                // `agent_env` answers no other error today; one would keep the
                // pass from starting and be logged as itself.
                other => PassFailure::Service(other),
            })
    }

    /// The run both passes share: the program's start gate, from before the
    /// environment resolves until the run has ended and its end was told (a
    /// change of the program's sign-in folder never begins inside a pass),
    /// then the hold's look, the environment, the pass's masker, the request
    /// `request` builds from that environment, the run and its end. The
    /// masker is returned with the result, to read the program's output.
    async fn gated_run<'m>(
        &self,
        pass_program: AgentProgram,
        masker: &'m mut Option<Masker>,
        program: &mut AgentProgram,
        request: impl FnOnce(AgentEnv) -> crate::harness::StructuredRequest,
    ) -> Result<(StructuredResult, &'m mut Masker), PassFailure> {
        let gate = self.inner.agents.start_gate(pass_program).await;
        self.pass_admitted(pass_program)?;
        let env = self.pass_env(pass_program).await?;
        let masker = masker.insert(Masker::new(&env));
        *program = pass_program;
        let result = self.inner.harness.run_structured(request(env)).await;
        self.record_pass_end(pass_program, &result).await;
        drop(gate);
        Ok((result?, masker))
    }

    pub(super) async fn run_pass1(
        &self,
        id: IntentId,
        masker: &mut Option<Masker>,
        program: &mut AgentProgram,
    ) -> Result<(), PassFailure> {
        let Some(intent) = self.polishing(id, 1).await? else {
            return Ok(());
        };
        let root = self.repo_root(&intent).await?;
        let (pass_program, model, effort) = self.pass_program().await?;
        let (intent_ref, root_ref) = (&intent, &root);
        let (result, masker) = self
            .gated_run(pass_program, masker, program, move |env| {
                pass1_request(intent_ref, root_ref, pass_program, model, effort, env)
            })
            .await?;
        self.record_polish(id, pass_program, result.usage.as_ref())
            .await;
        // The program's output: masked before anything reads it.
        let mut raw = result.value;
        masker.mask_json(&mut raw);
        // The title makes the slug, which names the agent's branch and
        // folder: it holds no variable's name, as the log does not.
        if let Some(serde_json::Value::String(title)) = raw.get_mut("title") {
            *title = masker.mask_for_log(title);
        }
        let mut polished = intent.content.clone();
        apply_pass1(&mut polished, &raw)?;

        let reservation = self.reserve(id).await;
        // Nothing else changes an intent while it polishes; re-read anyway so
        // a superseded job (e.g. failed by `recover`) cannot overwrite it.
        let Some(mut intent) = self.polishing(id, 1).await? else {
            return Ok(());
        };
        let intent_seed_kind = intent.seed.kind;
        let c = &mut intent.content;
        c.title = polished.title;
        c.kind = intent_seed_kind.unwrap_or(polished.kind);
        c.current_behavior = polished.current_behavior;
        c.questions = polished.questions;
        let start_pass2 = c.questions.is_empty();
        intent.phase = if start_pass2 {
            Phase::Polishing { pass: 2 }
        } else {
            Phase::Questions
        };
        touch(&mut intent);
        self.save_with_title_slug(&mut intent, VersionAuthor::Polish1)
            .await?;
        self.publish_updated(&intent);
        drop(reservation);
        if start_pass2 {
            self.start_polish(id, 2);
        }
        Ok(())
    }

    pub(super) async fn run_pass2(
        &self,
        id: IntentId,
        masker: &mut Option<Masker>,
        program: &mut AgentProgram,
    ) -> Result<(), PassFailure> {
        let Some(intent) = self.polishing(id, 2).await? else {
            return Ok(());
        };
        let root = self.repo_root(&intent).await?;
        let ctx = self.dep_context(&intent).await?;
        let (pass_program, model, effort) = self.pass_program().await?;
        let (intent_ref, root_ref, candidates) = (&intent, &root, &ctx.candidates);
        let (result, masker) = self
            .gated_run(pass_program, masker, program, move |env| {
                pass2_request(
                    intent_ref,
                    root_ref,
                    pass_program,
                    model,
                    effort,
                    candidates,
                    env,
                )
            })
            .await?;
        self.record_polish(id, pass_program, result.usage.as_ref())
            .await;
        // The program's output: masked before anything reads it.
        let mut raw = result.value;
        masker.mask_json(&mut raw);
        let mut polished = intent.content.clone();
        let report = apply_pass2(&mut polished, &raw, &ctx)?;
        for (given, why) in &report.dropped_dependencies {
            // What the model gave, masked first (a cut could split a value),
            // then one cleaned line of at most 64 characters: the model may
            // have written what a stranger's ticket asked for, line breaks
            // included. `why` is the daemon's own words.
            let given = smithagents_core::text::line(&masker.mask_for_log(given), 64);
            tracing::debug!(intent_id = %id, candidate = %given, "dropped a proposed dependency: {why}");
        }

        let _reservation = self.reserve(id).await;
        let Some(mut intent) = self.polishing(id, 2).await? else {
            return Ok(());
        };
        let c = &mut intent.content;
        c.preconditions = polished.preconditions;
        c.criteria = polished.criteria;
        c.stories = polished.stories;
        c.depends_on = polished.depends_on;
        intent.phase = Phase::Review;
        // Every item the model adds is pending (fixed items are accepted), so
        // this is Complete only when the model added none.
        intent.state = if intent.is_complete_content() {
            IntentState::Complete
        } else {
            IntentState::Draft
        };
        touch(&mut intent);
        // The intent and its Polish2 version are stored together or not at all.
        self.inner
            .store
            .save_intent_with_version(&intent, &snapshot(&intent, VersionAuthor::Polish2))
            .await?;
        self.publish_updated(&intent);
        Ok(())
    }

    /// Records the usage a pass reported, when it reported any, through the
    /// limits monitor, as soon as its run returns: a pass whose output is
    /// then refused still counts. A record that cannot be saved is logged
    /// and the pass goes on.
    pub(super) async fn record_polish(
        &self,
        id: IntentId,
        program: AgentProgram,
        usage: Option<&TurnUsage>,
    ) {
        let (Some(usage), Some(monitor)) = (usage, self.inner.agents.limits()) else {
            return;
        };
        if let Err(e) = monitor.record_polish(program, id, usage).await {
            tracing::warn!(intent_id = %id, "could not record the usage of a polish pass: {e}");
        }
    }

    /// Tells the program status how a pass ended, as soon as its run returns
    /// and before its output is read. A pass has no stream, so it shows only
    /// a refusal (`Refused`), a completion (`Answered`) or nothing: every
    /// other failure counts nothing, as its output cannot show whether the
    /// program began. No agent is named: the pass is no agent's run.
    async fn record_pass_end(
        &self,
        program: AgentProgram,
        result: &Result<StructuredResult, HarnessError>,
    ) {
        let end = match result {
            Ok(_) => RunEnd::Answered,
            Err(HarnessError::Refused(_)) => RunEnd::Refused,
            Err(_) => RunEnd::NotCounted,
        };
        if let Some(programs) = self.inner.agents.programs() {
            programs.record_run(program, end, None).await;
        }
        // Then the agents' source, as for a turn: a pass has no stream, so
        // it says only that it was refused or that it completed, and no key
        // source; any other failure says nothing.
        let signal = match result {
            Ok(_) => Some((None, TurnEnded::Completed)),
            Err(HarnessError::Refused(_)) => Some((
                Some(TurnRefusal::Refused),
                TurnEnded::Failed { status_key: false },
            )),
            Err(_) => None,
        };
        if let Some((refusal, ended)) = signal {
            let signal = TurnSignal {
                key_source: None,
                refusal,
                ended,
                credential_expires_at: None,
            };
            self.inner.agents.note_turn(program, signal).await;
        }
    }

    /// The intent, if it still exists and is in `Polishing{pass}`.
    pub(super) async fn polishing(
        &self,
        id: IntentId,
        pass: u8,
    ) -> Result<Option<Intent>, StoreError> {
        let intent = self.inner.store.get_intent(id).await?;
        Ok(intent.filter(|i| i.phase == Phase::Polishing { pass }))
    }

    pub(super) async fn repo_root(&self, intent: &Intent) -> Result<PathBuf, PassFailure> {
        let repo = self.inner.store.get_repo(intent.repo_id).await?;
        Ok(repo.ok_or(PassFailure::RepoMissing)?.path)
    }

    /// Candidates are the other intents of the same repository, in any state;
    /// edges are their confirmed (accepted) depends-on items.
    pub(super) async fn dep_context(&self, intent: &Intent) -> Result<DepContext, StoreError> {
        let same_repo = self
            .inner
            .store
            .list_intents(IntentFilter {
                state: None,
                repo_id: Some(intent.repo_id),
            })
            .await?;
        let mut candidates = Vec::new();
        let mut edges = HashMap::new();
        for other in same_repo.into_iter().filter(|o| o.id != intent.id) {
            let confirmed: Vec<IntentId> = other
                .content
                .depends_on
                .iter()
                .filter(|d| d.status == ItemStatus::Accepted)
                .filter_map(|d| d.intent_ref)
                .collect();
            if !confirmed.is_empty() {
                edges.insert(other.id, confirmed);
            }
            candidates.push(Candidate {
                id: other.id,
                slug: other.slug,
                title: other.content.title,
                state: other.state,
            });
        }
        Ok(DepContext {
            self_id: intent.id,
            candidates,
            edges,
        })
    }

    /// Saves the intent together with a version of its content by `author`
    /// (both stored or neither). While it has never been sent, its slug first
    /// follows the title: `slugify(title)`, then `-2`, `-3`... until unique in
    /// the repository. A concurrent writer taking the slug between the check
    /// and the save makes the save conflict, which rolls the version back too,
    /// and the slug is picked again.
    pub(super) async fn save_with_title_slug(
        &self,
        intent: &mut Intent,
        author: VersionAuthor,
    ) -> Result<(), StoreError> {
        let store = &self.inner.store;
        if intent.sent_at.is_some() {
            store
                .save_intent_with_version(intent, &snapshot(intent, author))
                .await?;
            return Ok(());
        }
        let stored_slug = intent.slug.clone();
        let base = slugify(&intent.content.title);
        let mut attempt = 1;
        loop {
            intent.slug = self.free_slug(intent.repo_id, &base, &stored_slug).await?;
            match store
                .save_intent_with_version(intent, &snapshot(intent, author))
                .await
            {
                Ok(_version) => return Ok(()),
                Err(StoreError::Conflict(_)) if attempt < SLUG_SAVE_ATTEMPTS => attempt += 1,
                Err(e) => return Err(e),
            }
        }
    }

    /// The first of `base`, `base-2`, `base-3`... not taken in the repository
    /// by another intent (`own` is the intent's current slug).
    pub(super) async fn free_slug(
        &self,
        repo_id: RepoId,
        base: &str,
        own: &str,
    ) -> Result<String, StoreError> {
        let mut n = 1;
        loop {
            let slug = numbered_slug(base, n);
            if slug == own || !self.inner.store.slug_exists(repo_id, &slug).await? {
                return Ok(slug);
            }
            n += 1;
        }
    }

    /// Records `Failed{pass, message}`, retrying a failing store a few times;
    /// if it still fails, the next daemon start's [`Self::recover`] does it.
    pub(super) async fn fail_polish(&self, id: IntentId, pass: u8, message: String) {
        for attempt in 1..=FAIL_ATTEMPTS {
            match self.record_failure(id, pass, message.clone()).await {
                Ok(_) => return,
                Err(e) => {
                    tracing::error!(intent_id = %id, pass, attempt, "could not record a polish failure: {e}");
                    if attempt < FAIL_ATTEMPTS {
                        tokio::time::sleep(Duration::from_millis(100 * u64::from(attempt))).await;
                    }
                }
            }
        }
    }

    /// Sets `Failed{pass, message}` if the intent is still in
    /// `Polishing{pass}`; true when it did.
    pub(super) async fn record_failure(
        &self,
        id: IntentId,
        pass: u8,
        message: String,
    ) -> Result<bool, StoreError> {
        let _reservation = self.reserve(id).await;
        let Some(mut intent) = self.polishing(id, pass).await? else {
            return Ok(false);
        };
        intent.phase = Phase::Failed { pass, message };
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(true)
    }

    /// `intent-<first 8 hex of the id>`, lengthened one step at a time in the
    /// (practically impossible) case that the repository already has it.
    pub(super) async fn provisional_slug(
        &self,
        repo_id: RepoId,
        id: IntentId,
    ) -> Result<String, IntentError> {
        let hex = id.0.simple().to_string();
        for len in (8..=hex.len()).step_by(4) {
            let slug = format!("intent-{}", &hex[..len]);
            if !self.inner.store.slug_exists(repo_id, &slug).await? {
                return Ok(slug);
            }
        }
        // A full id is unique, so this only trips on a corrupted store.
        Err(IntentError::Store(StoreError::Conflict(
            "slug collision".into(),
        )))
    }
}

/// Why a polish pass produced no result. Only [`Self::user_message`] reaches
/// the intent; the details (which may quote model output) go to the log, as
/// [`Self::logged`] gives them, masked.
#[derive(Debug, thiserror::Error)]
pub(super) enum PassFailure {
    #[error(transparent)]
    Harness(#[from] HarnessError),
    #[error(transparent)]
    Output(#[from] PolishError),
    #[error("the intent's repository is not registered")]
    RepoMissing,
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The agent's environment did not resolve, so the pass did not start:
    /// the source's sentence, which names variables of `secrets.toml`.
    #[error("{0}")]
    AgentEnv(String),
    /// The agent service could not answer for the environment, for another
    /// reason than the environment's (none today), so the pass did not start.
    #[error(transparent)]
    Service(ServiceError),
    /// The pass's program is held on this runtime, so the pass did not
    /// start: the hold's sentence, which holds the program's name and the
    /// hold's kind only.
    #[error("{0}")]
    Held(String),
}

impl PassFailure {
    /// The failure as the daemon's log gives it: its message, but for
    /// `AgentEnv` only its class, which names no variable, and for `Service`
    /// what [`ServiceError::logged`] gives.
    pub(super) fn logged(&self) -> Cow<'_, str> {
        match self {
            PassFailure::AgentEnv(_) => Cow::Borrowed(AGENT_ENV_CLASS),
            PassFailure::Service(e) => e.logged(),
            // By class, as every refusal for a hold is logged: the sentence
            // holds the program's name and the hold's kind only.
            PassFailure::Held(_) => Cow::Borrowed(PROGRAM_HELD_CLASS),
            // The program and its class only: the sentence of a flag's file
            // that is gone names that file.
            PassFailure::Harness(HarnessError::ProgramUnavailable { program, .. }) => {
                Cow::Owned(format!("{} cannot run here", program.name()))
            }
            // By class: the refusal's text is the program's own.
            PassFailure::Harness(HarnessError::Refused(_)) => {
                Cow::Borrowed("the program refused its sign-in")
            }
            // A fixed word: a run's failure text is the program's own, and
            // in a container it is the engine's, which can name a variable,
            // an image or a file.
            PassFailure::Harness(HarnessError::Failed(_)) => {
                Cow::Borrowed("the program's run failed")
            }
            // By name, so that a new variant is logged only once someone
            // decides how; the caller masks these with the pass's masker.
            PassFailure::Harness(_)
            | PassFailure::Output(_)
            | PassFailure::RepoMissing
            | PassFailure::Store(_) => Cow::Owned(self.to_string()),
        }
    }

    /// A fixed, user-readable sentence: never prompt text or model output.
    /// A pass whose environment did not resolve says why, in its source's
    /// sentence.
    pub(super) fn user_message(&self, pass: u8, program: AgentProgram) -> String {
        match self {
            PassFailure::Harness(HarnessError::Timeout) => {
                format!("polish pass {pass} timed out; retry")
            }
            PassFailure::Harness(HarnessError::Spawn(_)) => format!(
                "polish pass {pass} could not start {}; check that it is installed, then retry",
                program.name()
            ),
            PassFailure::Harness(HarnessError::MissingCwd(_)) => format!(
                "polish pass {pass} could not find the repository's folder; check that it is still there, then retry"
            ),
            PassFailure::Harness(HarnessError::Failed(_) | HarnessError::Refused(_)) => {
                format!("polish pass {pass} failed in {}; retry", program.name())
            }
            PassFailure::Harness(HarnessError::InvalidOutput(_)) => {
                format!("polish pass {pass} got unreadable output from the model; retry")
            }
            PassFailure::Harness(HarnessError::ProgramTooOld { program, needs, .. }) => format!(
                "polish pass {pass} could not run: {program} is older than this version of \
                 SmithAgents needs ({needs} or later) and must be updated"
            ),
            PassFailure::Harness(HarnessError::ProgramLacksOption { program, option }) => {
                format!(
                    "polish pass {pass} could not run: this version of {program} lacks an \
                     option SmithAgents needs ({option})"
                )
            }
            PassFailure::Harness(HarnessError::ProgramUnavailable { sentence, .. }) => {
                format!("polish pass {pass} could not start: {sentence}")
            }
            PassFailure::Harness(HarnessError::ModeRefused { sentence }) => {
                format!("polish pass {pass} could not start: {sentence}")
            }
            PassFailure::Output(_) => {
                format!("polish pass {pass} got output from the model that could not be used; retry")
            }
            PassFailure::RepoMissing => {
                format!("polish pass {pass} could not find the intent's repository")
            }
            PassFailure::Store(_) => format!("polish pass {pass} could not save its result; retry"),
            PassFailure::AgentEnv(sentence) | PassFailure::Held(sentence) => {
                format!("polish pass {pass} could not start: {sentence}")
            }
            PassFailure::Service(_) => format!("polish pass {pass} could not start; retry"),
        }
    }
}

pub(super) fn stopped_message(pass: u8) -> String {
    format!("polish pass {pass} stopped unexpectedly; retry")
}

/// Armed for the life of a polish job; dropped armed (the job was cancelled,
/// or a panic escaped it), it records the failure from a new task so the
/// intent does not stay `Polishing`.
pub(super) struct PolishGuard {
    svc: Option<IntentService>,
    id: IntentId,
    pass: u8,
}

impl PolishGuard {
    fn disarm(mut self) {
        self.svc = None;
    }
}

impl Drop for PolishGuard {
    fn drop(&mut self) {
        let Some(svc) = self.svc.take() else {
            return;
        };
        let (id, pass) = (self.id, self.pass);
        tracing::warn!(intent_id = %id, pass, "polish job ended without an outcome");
        // A runtime that is shutting down drops the task; `recover` then
        // fails the intent at the next start.
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move { svc.fail_polish(id, pass, stopped_message(pass)).await });
        }
    }
}
