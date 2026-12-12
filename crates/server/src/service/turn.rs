use smithagents_core::agent::{TurnMode, KEY_SOURCE_NOTICE};

use super::containers::is_container;
use super::key_source::KeyTurn;
use super::*;
use crate::harness::TurnPlace;
use crate::programs::{ProgramBinding, ProgramService, Unusable};
use crate::sandbox::SandboxTurnEnd;

impl AgentService {
    /// Records the user's message and starts a turn, returning the message.
    /// Agents in any open state may be messaged (a `Dead` agent resumes its
    /// session); only one turn per agent runs at a time, and only one among
    /// the agents that work in place in one plain folder: while another's
    /// runs, the message is refused with `FolderBusy` and not kept.
    ///
    /// A message to an agent whose program is held is refused with
    /// `ProgramHeld` and not kept (a probing program lets it through).
    ///
    /// Once the agent (and its folder) is claimed, the agent environment is
    /// resolved ([`Self::agent_env`]); while it does not resolve, the message
    /// is refused with `AgentEnvUnresolved` and not kept. The turn is given
    /// its variables, and what it prints is masked.
    ///
    /// The turn runs in Agent mode ([`Self::send_message_as`]).
    ///
    /// # Errors
    ///
    /// As [`Self::send_message_as`]; a mode is never refused.
    pub async fn send_message(
        &self,
        id: AgentId,
        text: String,
    ) -> Result<ChatMessage, ServiceError> {
        self.send_message_as(id, text, TurnMode::Agent).await
    }

    /// As `send_message`, with the person's mode.
    ///
    /// Once the agent is claimed and before anything else, a mode its
    /// program does not offer is refused with `ModeUnsupported`, and Ask or
    /// Plan for an agent in a Strands Box with `ModeUnavailable`: nothing is
    /// kept and nothing starts. The person's message is kept with its mode.
    ///
    /// # Errors
    ///
    /// `ModeUnsupported` and `ModeUnavailable` as above; then as
    /// `send_message`: `agent_not_found`, `agent_closed`, `turn_in_progress`,
    /// `FolderBusy`, `ProgramUnavailable`, `ProgramHeld`,
    /// `AgentEnvUnresolved`, a refusal of the agent's container or sandbox,
    /// and the store's.
    pub async fn send_message_as(
        &self,
        id: AgentId,
        text: String,
        mode: TurnMode,
    ) -> Result<ChatMessage, ServiceError> {
        let (agent, reservation) = self.reserve_turn(id).await?;
        if let Err(refused) = self.mode_refusal(&agent, mode) {
            // By its code and the mode's word, never the sentence.
            tracing::debug!(
                agent_id = %id,
                mode = mode.word(),
                code = refused.status_and_code().1,
                "a message was refused for its mode"
            );
            return Err(refused);
        }
        let mut binding = None;
        // Once the agent is claimed and before its environment resolves: a
        // program that cannot run keeps nothing, and the dropped reservation
        // releases the agent and its folder.
        if let Some(programs) = self.programs() {
            if let Err(unusable) = usable_for_message(&programs, &agent, &mut binding).await {
                let refused = ServiceError::ProgramUnavailable(unusable.for_message());
                self.log_refusal(id, &refused);
                return Err(refused);
            }
            self.inner
                .program_refusal_warned
                .store(false, Ordering::Relaxed);
            // A held program keeps nothing: refused before the message is
            // kept and before the environment resolves.
            if let Err(held) = programs.admit(agent.program, Use::Message) {
                let refused = ServiceError::ProgramHeld(refusal_sentence(agent.program, held));
                self.log_held_refusal(id, agent.program, &refused);
                return Err(refused);
            }
            self.inner
                .held_warned
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&agent.program);
        }
        let env = match self.agent_env(agent.program).await {
            Ok(env) => env,
            Err(e @ ServiceError::ProgramHeld(_)) => {
                // A hold the source made while it resolved: logged as any
                // refusal for a hold, not as the environment's.
                self.log_held_refusal(id, agent.program, &e);
                return Err(e);
            }
            Err(e) => {
                self.log_refusal(id, &e);
                return Err(e);
            }
        };
        // A container agent's work, sign-in and engine are checked before its
        // message is kept; a refusal drops the reservation.
        let place = match self.turn_place(&agent, binding.as_ref(), &env, true).await {
            Ok(place) => place,
            Err(e) => {
                self.log_refusal(id, &e);
                return Err(e);
            }
        };
        self.start_turn(id, agent.program, text, mode, env, place, reservation)
            .await
    }

    /// Whether `agent` may run a turn in `mode`: a mode its program's
    /// manifest does not name is `ModeUnsupported` (with no program status
    /// connected, every mode passes), and Ask or Plan in a Strands Box is
    /// `ModeUnavailable`.
    fn mode_refusal(&self, agent: &Agent, mode: TurnMode) -> Result<(), ServiceError> {
        if self
            .programs()
            .is_some_and(|programs| !programs.modes_of(agent.program).contains(&mode))
        {
            return Err(ServiceError::ModeUnsupported);
        }
        let in_a_box = agent
            .sandbox
            .is_some_and(|sandbox| sandbox.provider == SandboxKind::StrandsBox);
        if mode != TurnMode::Agent && in_a_box {
            return Err(ServiceError::ModeUnavailable);
        }
        Ok(())
    }

    /// `send_message` with an environment resolved already: an intent's
    /// start resolves it once, before it makes anything, and gives it to its
    /// agent's first message, which does not ask the source again.
    pub(crate) async fn send_message_with(
        &self,
        id: AgentId,
        text: String,
        env: AgentEnv,
    ) -> Result<ChatMessage, ServiceError> {
        let (agent, reservation) = self.reserve_turn(id).await?;
        let mut binding = None;
        if let Some(programs) = self.programs() {
            // With no programs service the binding stays `None`, and `turn_place`
            // answers `NOT_INSTALLED` for a container agent: no engine is
            // connected either, so nothing could run its container.
            if is_container(&agent) {
                binding = Some(programs.binding(agent.program).map_err(|unusable| {
                    ServiceError::ProgramUnavailable(unusable.for_message())
                })?);
            }
        }
        // An intent's start is not a person's press: it takes the engine's
        // kept answer, as its making did. Its turns run in Agent mode.
        let place = self
            .turn_place(&agent, binding.as_ref(), &env, false)
            .await?;
        self.start_turn(
            id,
            agent.program,
            text,
            TurnMode::Agent,
            env,
            place,
            reservation,
        )
        .await
    }

    /// Claims open agent `id` for a turn, and the folder too for an agent
    /// that works in place; the agent it loaded comes beside the claim.
    pub(super) async fn reserve_turn(
        &self,
        id: AgentId,
    ) -> Result<(Agent, Reservation), ServiceError> {
        let mut reservation = self.reserve(id, Slot::Turn)?;
        let agent = self.open_agent(id).await?;
        // An agent made while its repository had source control keeps its
        // own worktree, so only one that works in place takes the folder.
        if agent.works_in_place() {
            reservation.claim_folder(agent.repo_id)?;
        }
        Ok((agent, reservation))
    }

    /// Records the user's message, with its mode, and spawns its turn, given
    /// `env`.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn start_turn(
        &self,
        id: AgentId,
        program: AgentProgram,
        text: String,
        mode: TurnMode,
        env: AgentEnv,
        place: TurnPlace,
        reservation: Reservation,
    ) -> Result<ChatMessage, ServiceError> {
        let message = match self.append_as(id, Role::User, &text, Some(mode)).await {
            Ok(message) => message,
            Err(e) => {
                // A sandbox was begun for this turn (its secrets given, its
                // sandbox started), and no turn will end to clear it up.
                if let TurnPlace::Sandboxed(run) = place {
                    self.clear_up_unsent_turn(run, reservation);
                }
                return Err(e);
            }
        };
        // Nothing below awaits before the spawn, so a caller that stops waiting
        // cannot leave a recorded message without a turn. The task sets `Working`.
        let svc = self.clone();
        let message_id = message.id;
        self.inner.tasks.spawn(async move {
            svc.run_turn(id, program, message_id, text, mode, env, place, reservation)
                .await
        });
        Ok(message)
    }

    /// Logs a message refused for its environment by the failure's class and
    /// the agent, never its sentence: at `warn` for the first refusal since
    /// an environment last resolved, else at `debug`.
    pub(super) fn log_refusal(&self, id: AgentId, e: &ServiceError) {
        let logged = e.logged();
        let flag = match e {
            ServiceError::ProgramUnavailable(_) => &self.inner.program_refusal_warned,
            _ => &self.inner.refusal_warned,
        };
        if flag.swap(true, Ordering::Relaxed) {
            tracing::debug!(agent_id = %id, "{logged}");
        } else {
            tracing::warn!(agent_id = %id, "{logged}");
        }
    }

    /// Logs a message refused for its program's hold by the class and the
    /// agent, never the sentence (it holds the program's name and the hold's
    /// kind only; a log line is by class): at `warn` the first time for
    /// `program` since a message of it was last admitted, else at `debug`.
    /// Not [`Self::log_refusal`]: its flags are the environment's and the
    /// program's, and a held program has a set of its own.
    pub(super) fn log_held_refusal(&self, id: AgentId, program: AgentProgram, e: &ServiceError) {
        let logged = e.logged();
        let first = self
            .inner
            .held_warned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(program);
        if first {
            tracing::warn!(agent_id = %id, "{logged}");
        } else {
            tracing::debug!(agent_id = %id, "{logged}");
        }
    }

    /// Number of agents with a turn in flight (state `Working` or `Quiet`).
    pub fn running_agent_count(&self) -> usize {
        self.inner
            .reserved()
            .agents
            .values()
            .filter(|slot| **slot == Slot::Turn)
            .count()
    }

    /// Whether a turn is in flight for agent `id`: from the moment
    /// `send_message` accepts the message until the turn's final state is
    /// recorded. That is state `Working` or `Quiet`, plus the instant before
    /// the turn's task records `Working`.
    pub fn turn_in_flight(&self, id: AgentId) -> bool {
        self.inner.reserved().agents.get(&id) == Some(&Slot::Turn)
    }

    /// A turn is in flight among the in-place agents of `repo`: from the
    /// moment `send_message` accepts its message until its final state is
    /// recorded, as [`Self::turn_in_flight`] says of the agent.
    pub fn folder_busy(&self, repo: RepoId) -> bool {
        self.inner.reserved().folders.contains(&repo)
    }

    /// Atomically claims `id` for `slot`, failing if it is already claimed.
    pub(super) fn reserve(&self, id: AgentId, slot: Slot) -> Result<Reservation, ServiceError> {
        match self.inner.reserved().agents.entry(id) {
            Entry::Occupied(held) => Err(match held.get() {
                // A change of the program's sign-in folder answers as a
                // turn does: the caller tries again when it ends.
                Slot::Turn | Slot::SignInChange => ServiceError::TurnInProgress,
                Slot::Delivering => ServiceError::DeliveryInProgress,
                Slot::Cleaning => ServiceError::SandboxCleaning,
                Slot::Closing => ServiceError::AgentClosed,
            }),
            Entry::Vacant(free) => {
                free.insert(slot);
                Ok(Reservation {
                    inner: Arc::clone(&self.inner),
                    id,
                    folder: None,
                    armed: true,
                })
            }
        }
    }

    pub(super) async fn append(
        &self,
        id: AgentId,
        role: Role,
        text: &str,
    ) -> Result<ChatMessage, ServiceError> {
        self.append_as(id, role, text, None).await
    }

    /// As `append`, with the person's mode; `append` is this with `None`.
    pub(super) async fn append_as(
        &self,
        id: AgentId,
        role: Role,
        text: &str,
        mode: Option<TurnMode>,
    ) -> Result<ChatMessage, ServiceError> {
        let message = self
            .inner
            .store
            .append_message_as(id, role, text, mode)
            .await?;
        self.inner
            .bus
            .publish(EventKind::MessageAppended(message.clone()));
        Ok(message)
    }

    /// Persists `state` and returns the updated agent, without publishing.
    pub(super) async fn persist_state(
        &self,
        id: AgentId,
        state: AgentState,
    ) -> Result<Agent, ServiceError> {
        self.inner.store.update_agent_state(id, state).await?;
        self.inner
            .store
            .get_agent(id)
            .await?
            .ok_or(ServiceError::AgentNotFound)
    }

    pub(super) async fn set_state(
        &self,
        id: AgentId,
        state: AgentState,
    ) -> Result<(), ServiceError> {
        let agent = self.persist_state(id, state).await?;
        self.inner.bus.publish(EventKind::AgentUpdated(agent));
        Ok(())
    }

    /// Owns the turn from start to final state. Store errors and panics inside
    /// the turn are recorded as a failure, so the agent always ends `Done` or `Dead`.
    ///
    /// The turn has one [`Masker`], made from `env`: it masks the turn's
    /// stream, and each failure that does not come through it, before that
    /// is kept or logged.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_turn(
        self,
        id: AgentId,
        program: AgentProgram,
        message_id: MessageId,
        prompt: String,
        mode: TurnMode,
        env: AgentEnv,
        place: TurnPlace,
        reservation: Reservation,
    ) {
        let masker = Arc::new(Masker::new(&env));
        let key_turn = self.key_turn(program, mode, &env, &place);
        let mut watch = RunWatch::default();
        // Read before `place` moves into the turn: a container's or a
        // sandbox's turn signs in with the token or the variable it carries,
        // so its sign-in readings are another's and are never noted (they
        // must not hold the host's agents). A container turn's limit and
        // failing readings count as any turn's; a sandboxed turn's usage
        // limit and answers count as a host turn's do, but its refusals, and
        // a failure before the program began, do not, since the sandbox
        // itself may have caused them.
        let signs_in_inside = place.signs_in_inside();
        // The run and the turn's start, kept for the tool's after-steps.
        let sandboxed = match &place {
            TurnPlace::Sandboxed(run) => Some((run.clone(), Utc::now())),
            _ => None,
        };
        let outcome = AssertUnwindSafe(self.drive_turn(
            id, message_id, prompt, mode, env, place, &masker, &mut watch,
        ))
        .catch_unwind()
        .await;
        // What the run's end says is read before anything below can wake the
        // scheduler, and a store error or a panic counts nothing.
        let (end, run_end, signal) = match outcome {
            Ok(Ok(end)) => {
                let run_end = self.run_end_of(&end, &watch, mode);
                let signal = self.signal_of(&end, &watch, mode);
                // After the turn's reply or its failure, before its end.
                self.tell_key_source(id, key_turn.as_ref(), &watch, &masker)
                    .await;
                (end, run_end, signal)
            }
            Ok(Err(e)) => {
                let end = self
                    .abort_turn(id, &e.to_string(), &e.logged(), &masker)
                    .await;
                (end, RunEnd::NotCounted, None)
            }
            Err(panic) => {
                let cause = crate::lifecycle::panic_message(&*panic);
                let end = self.abort_turn(id, &cause, &cause, &masker).await;
                (end, RunEnd::NotCounted, None)
            }
        };
        // However the turn ended, and before the end state is published: the
        // tool's after-steps, and the record stored. The agent's slot is held
        // until they end.
        // The clearing up again the tool may ask for waits until the agent is
        // let go, below: its wait never begins while this turn holds the agent.
        let mut again = None;
        if let Some((run, started_at)) = sandboxed {
            let done = matches!(end, TurnEnd::Done);
            let turn = SandboxTurnEnd {
                done,
                ended_by_itself: done && watch.has_run_out(),
                stopping: self.inner.tasks.token().is_cancelled(),
            };
            again = self
                .after_sandboxed_turn(message_id, run, started_at, turn, &masker)
                .await;
        }
        // Before the agent is released: the release wakes the scheduler,
        // which must not start another intent into a program that this end
        // just held. The program's own hold reads the end first, then the
        // agents' source, so the more specific reason is the last word.
        self.record_run_end(program, run_end, id).await;
        if let Some(signal) = signal.filter(|_| !signs_in_inside) {
            self.note_turn(program, signal).await;
        }
        match self.persist_state(id, end.state()).await {
            Ok(agent) => reservation.release_with(EventKind::AgentUpdated(agent)),
            Err(e) => {
                tracing::error!(
                    agent_id = %id,
                    "could not record the end of a turn: {}",
                    masker.mask_for_log(&e.logged())
                );
                drop(reservation);
            }
        }
        self.inner.deltas.prune(id);
        if let Some(again) = again {
            self.clean_again_later(again);
        }
    }

    /// How a turn's end reads for its program's hold: a turn that completed
    /// answered; one that died is read from what its events said, unless the
    /// daemon was stopping (a stop is not the program's fault), or it is a
    /// refusal that [`signed_in_apart`] sets aside.
    fn run_end_of(&self, end: &TurnEnd, watch: &RunWatch, mode: TurnMode) -> RunEnd {
        match end {
            TurnEnd::Done => watch.completed(),
            TurnEnd::Dead if self.inner.tasks.token().is_cancelled() => RunEnd::NotCounted,
            TurnEnd::Dead => match watch.failed() {
                RunEnd::Refused if signed_in_apart(mode, watch) => RunEnd::NotCounted,
                run_end => run_end,
            },
        }
    }

    /// What a turn's end tells the agents' source: what its stream read, unless
    /// the daemon was stopping (a stop is not the program's fault), the
    /// stream never started, or [`signed_in_apart`] sets the turn aside.
    fn signal_of(&self, end: &TurnEnd, watch: &RunWatch, mode: TurnMode) -> Option<TurnSignal> {
        match end {
            TurnEnd::Dead if self.inner.tasks.token().is_cancelled() => None,
            _ if signed_in_apart(mode, watch) => None,
            TurnEnd::Done | TurnEnd::Dead => watch.signal(),
        }
    }

    /// What a turn of `program` in `mode` runs under, as the key-source
    /// notice compares it: the names of the program's sign-in variables in
    /// `env`, never a value. `None` for a turn in a container or a sandbox
    /// ([`TurnPlace::signs_in_inside`]): it signs in with what its container
    /// or sandbox carries, and its sign-in readings are never noted either.
    fn key_turn(
        &self,
        program: AgentProgram,
        mode: TurnMode,
        env: &AgentEnv,
        place: &TurnPlace,
    ) -> Option<KeyTurn> {
        if place.signs_in_inside() {
            return None;
        }
        let rules = self.programs().map(|programs| programs.rules());
        let sign_in = env
            .names()
            .filter(|name| rules.as_ref().and_then(|rules| rules.program_of(name)) == Some(program))
            .map(str::to_owned)
            .collect();
        Some(KeyTurn {
            program,
            mode,
            sign_in,
        })
    }

    /// Keeps what the turn read of its key (`watch`), and after an Ask or
    /// Plan turn that read another source than the agent's Agent turns,
    /// keeps the notice as an assistant message of the daemon's own
    /// ([`KEY_SOURCE_NOTICE`]; [`super::key_source`]). An Ask or Plan turn
    /// that found no sign-in ([`signed_in_apart`]) read no source: it did not
    /// sign in at all, so it never says it signed in another way. Nothing
    /// for a turn with no [`KeyTurn`] (in a container or a sandbox), nor
    /// while the daemon stops. A notice that cannot be kept is logged and
    /// the turn ends as it would have.
    async fn tell_key_source(
        &self,
        id: AgentId,
        turn: Option<&KeyTurn>,
        watch: &RunWatch,
        masker: &Masker,
    ) {
        let Some(turn) = turn else {
            return;
        };
        if self.inner.tasks.token().is_cancelled() {
            return;
        }
        let source = watch
            .key_source()
            .filter(|_| !signed_in_apart(turn.mode, watch));
        if !self.inner.key_sources().turn_ended(id, turn, source) {
            return;
        }
        tracing::debug!(
            agent_id = %id,
            mode = turn.mode.word(),
            "a turn signed in another way than the agent's Agent turns"
        );
        if let Err(e) = self.append(id, Role::Assistant, KEY_SOURCE_NOTICE).await {
            tracing::error!(
                agent_id = %id,
                "could not record the key-source notice: {}",
                masker.mask_for_log(&e.logged())
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn drive_turn(
        &self,
        id: AgentId,
        message_id: MessageId,
        prompt: String,
        mode: TurnMode,
        env: AgentEnv,
        place: TurnPlace,
        masker: &Arc<Masker>,
        watch: &mut RunWatch,
    ) -> Result<TurnEnd, ServiceError> {
        if matches!(place, TurnPlace::Container(_)) {
            // The engine's and the image's failures are not the program's.
            watch.in_container();
        }
        if matches!(place, TurnPlace::Sandboxed(_)) {
            // The sandbox's proxy, its pack or the tool itself may fail a run.
            watch.sandboxed();
        }
        self.set_state(id, AgentState::Working).await?;
        // Read fresh: the previous turn may have recorded a new session id.
        let agent = self
            .inner
            .store
            .get_agent(id)
            .await?
            .ok_or(ServiceError::AgentNotFound)?;
        let mut session = agent.harness_session_id.clone();
        let mut recorder = TurnRecorder {
            monitor: self.limits(),
            program: agent.program,
            agent_id: id,
            intent_id: agent.intent_id,
            usage_reported: false,
        };
        // Its program's model and effort, as they are now: a change of the
        // agent defaults reaches the next turn. A stored model that is not
        // a model name is no model, and is logged by its kind alone.
        let defaults = self.inner.store.agent_defaults().await?;
        let settings = defaults.programs.of(agent.program);
        let request = TurnRequest {
            program: agent.program,
            prompt,
            cwd: agent.worktree_path,
            resume_session_id: agent.harness_session_id,
            model: crate::harness::programs::read_model(
                settings.model.clone(),
                "a turn",
                &self.inner.model_notes,
            ),
            effort: settings.effort,
            system_prompt_append: self.inner.store.agent_system_prompt_append(id).await?,
            env,
            place,
            mode,
        };
        // Everything that reads the turn's events reads them masked: the loop
        // below, and `wait_for_exit` after the turn's end.
        let started = tokio::select! {
            biased;
            _ = self.inner.tasks.cancelled() => {
                return self.record_failure(id, None, "daemon shutting down").await;
            }
            res = self.inner.harness.run_turn(request) => res,
        };
        let mut stream = match started {
            Ok(stream) => {
                watch.streaming();
                masked_events(stream, Arc::clone(masker))
            }
            // Before any event: the error's text, masked on its own.
            Err(e) => {
                return self
                    .record_failure(id, None, &masker.mask(&e.to_string()))
                    .await
            }
        };
        let mut reply = Reply::default();
        let mut quiet = false;
        let cancel = self.inner.tasks.token();
        loop {
            let next = if quiet {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        drop(stream);
                        return self
                            .record_failure(id, reply.take(), "daemon shutting down")
                            .await;
                    }
                    next = stream.next() => next,
                }
            } else {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        drop(stream);
                        return self
                            .record_failure(id, reply.take(), "daemon shutting down")
                            .await;
                    }
                    res = tokio::time::timeout(self.inner.quiet_after, stream.next()) => {
                        match res {
                            Ok(next) => next,
                            Err(_silent) => {
                                quiet = true;
                                self.set_state(id, AgentState::Quiet).await?;
                                continue;
                            }
                        }
                    }
                }
            };
            let Some(event) = next else {
                watch.ran_out();
                return self.record_failure(id, reply.take(), STREAM_ENDED).await;
            };
            if quiet {
                quiet = false;
                self.set_state(id, AgentState::Working).await?;
            }
            watch.see(&event);
            match event {
                HarnessEvent::SessionStarted { session_id } => {
                    self.save_session(id, &mut session, session_id).await?;
                }
                HarnessEvent::TextBlockStarted => reply.start_block(),
                HarnessEvent::AssistantText { text } => {
                    let appended = reply.push(&text);
                    self.inner.deltas.publish(id, message_id, appended);
                }
                HarnessEvent::ToolUse { name, summary } => {
                    // The text so far came before this call.
                    self.save_reply(id, &mut reply).await?;
                    let text = if summary.is_empty() {
                        name
                    } else {
                        format!("{name}: {summary}")
                    };
                    self.append(id, Role::Tool, &text).await?;
                }
                HarnessEvent::TurnCompleted {
                    session_id,
                    is_error,
                    result_text,
                } => {
                    self.save_session(id, &mut session, session_id).await?;
                    if is_error {
                        let reason = result_text
                            .filter(|t| !t.is_empty())
                            .unwrap_or_else(|| "the turn ended with an error".into());
                        let end = self.record_failure(id, reply.take(), &reason).await?;
                        let grace = self.inner.exit_grace();
                        wait_for_exit(id, stream, &mut recorder, watch, cancel, grace).await;
                        return Ok(end);
                    }
                    self.save_reply(id, &mut reply).await?;
                    // The result repeats the final text, which normally
                    // streamed already; it is only used when nothing did.
                    if !reply.taken_any {
                        if let Some(text) = result_text.filter(|t| !t.trim().is_empty()) {
                            self.append(id, Role::Assistant, &text).await?;
                        }
                    }
                    // The reply is complete, but a process that then fails still failed.
                    let grace = self.inner.exit_grace();
                    return match wait_for_exit(id, stream, &mut recorder, watch, cancel, grace)
                        .await
                    {
                        Some(failure) => self.record_failure(id, None, &failure).await,
                        None => Ok(TurnEnd::Done),
                    };
                }
                HarnessEvent::Failed { message } => {
                    return self.record_failure(id, reply.take(), &message).await;
                }
                HarnessEvent::Usage(usage) => recorder.usage(&usage).await,
                HarnessEvent::RateLimit(reading) => recorder.plan(&reading).await,
                // The watch read it above.
                HarnessEvent::Refusal(_)
                | HarnessEvent::SignIn(_)
                | HarnessEvent::OptionRefused => {}
            }
        }
    }

    pub(super) async fn save_session(
        &self,
        id: AgentId,
        current: &mut Option<String>,
        session_id: String,
    ) -> Result<(), ServiceError> {
        if session_id.is_empty() || current.as_deref() == Some(session_id.as_str()) {
            return Ok(());
        }
        self.inner
            .store
            .set_harness_session(id, &session_id)
            .await?;
        *current = Some(session_id);
        Ok(())
    }

    /// Saves the pending assistant text, if any, as its own message.
    pub(super) async fn save_reply(
        &self,
        id: AgentId,
        reply: &mut Reply,
    ) -> Result<(), ServiceError> {
        if let Some(text) = reply.take() {
            self.append(id, Role::Assistant, &text).await?;
        }
        Ok(())
    }

    /// Keeps the text streamed but not yet saved (`partial`), then records the
    /// failure. The session id is kept.
    ///
    /// Both are masked already, each on its own (never the two joined: a
    /// failure's stderr tail is found by the harness's words, which an agent
    /// can write too); the daemon's prefix goes before `reason` after that.
    pub(super) async fn record_failure(
        &self,
        id: AgentId,
        partial: Option<String>,
        reason: &str,
    ) -> Result<TurnEnd, ServiceError> {
        if let Some(partial) = partial {
            self.append(id, Role::Assistant, &partial).await?;
        }
        self.append(id, Role::Assistant, &format!("{FAILURE_PREFIX}{reason}"))
            .await?;
        Ok(TurnEnd::Dead)
    }

    /// Best-effort failure record for a turn that could not finish normally,
    /// of `cause` (an error's text, or a panic's): kept masked by name, and
    /// logged as `logged` (the error's [`ServiceError::logged`]) masked for
    /// the log, which names no variable. Each is masked on its own, before
    /// the daemon's words go before it.
    pub(super) async fn abort_turn(
        &self,
        id: AgentId,
        cause: &str,
        logged: &str,
        masker: &Masker,
    ) -> TurnEnd {
        tracing::error!(agent_id = %id, "turn aborted: {}", masker.mask_for_log(logged));
        let reason = format!("turn aborted: {}", masker.mask(cause));
        if let Err(e) = self.record_failure(id, None, &reason).await {
            tracing::error!(
                agent_id = %id,
                "could not record turn failure: {}",
                masker.mask_for_log(&e.logged())
            );
        }
        TurnEnd::Dead
    }
}

/// Whether a turn in `mode` found no sign-in at all and showed no other
/// refusal ([`RunWatch::not_signed_in`]) in a mode other than Agent. Ask and
/// Plan leave out the person's own Claude Code settings, so a key or key
/// helper set there reaches Agent turns only: such a turn says nothing of
/// the sign-in the Agent turns use. It is not counted toward the program's
/// hold and tells the agents' source nothing; the turn's own failure, in the
/// program's words, is what the chat shows.
fn signed_in_apart(mode: TurnMode, watch: &RunWatch) -> bool {
    mode != TurnMode::Agent && watch.not_signed_in()
}

/// Whether a message to `agent` may be kept as far as its program goes. A
/// program that runs on this computer must be runnable here. One that runs in
/// a container needs only its binding (what the container is given); the
/// binding is left in `binding`, which the container's checks take. So does
/// one in a sandbox that brings its own program, but its binding is not kept:
/// nothing of the sandbox's checks takes it.
async fn usable_for_message(
    programs: &ProgramService,
    agent: &Agent,
    binding: &mut Option<ProgramBinding>,
) -> Result<(), Unusable> {
    if is_container(agent) {
        *binding = Some(programs.binding(agent.program)?);
        return Ok(());
    }
    if agent
        .sandbox
        .is_some_and(|sandbox| sandbox.provider.runs_its_own_program())
    {
        return programs.binding(agent.program).map(|_| ());
    }
    programs.runnable(agent.program).await.map(|_| ())
}

/// Drains the rest of a completed turn's stream, bounded by `grace` (the
/// service's [`EXIT_GRACE`] unless a test shortened it), and returns the
/// first failure reported (such as a non-zero exit). The order of the CLI's
/// lines is not documented, so a usage report or a reading of the plan that
/// comes after the result is recorded too. Only the wait for the next event
/// is bounded, so a record is never cut off half saved.
pub(super) async fn wait_for_exit(
    id: AgentId,
    mut stream: BoxStream<'static, HarnessEvent>,
    recorder: &mut TurnRecorder,
    watch: &mut RunWatch,
    cancel: &tokio_util::sync::CancellationToken,
    grace: Duration,
) -> Option<String> {
    let deadline = tokio::time::Instant::now() + grace;
    let mut failure = None;
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                tracing::debug!(agent_id = %id, "stopping harness exit drain on shutdown");
                return failure;
            }
            res = tokio::time::timeout_at(deadline, stream.next()) => {
                match res {
                    Ok(Some(event)) => {
                        watch.see(&event);
                        match event {
                            HarnessEvent::Failed { message } => {
                                failure.get_or_insert(message);
                            }
                            HarnessEvent::Usage(usage) => recorder.usage(&usage).await,
                            HarnessEvent::RateLimit(reading) => recorder.plan(&reading).await,
                            _ => {}
                        }
                    }
                    Ok(None) => {
                        watch.ran_out();
                        return failure;
                    }
                    Err(_) => {
                        tracing::warn!(agent_id = %id, "harness still running {grace:?} after the turn; stopping it");
                        return None;
                    }
                }
            }
        }
    }
}
