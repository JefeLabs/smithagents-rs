use super::*;
use crate::service::StartGate;

impl IntentService {
    /// Sends a `Complete` intent to a new agent, writing its `Send` version.
    /// It starts now when every accepted dependency is `Resolved`, the queue
    /// has a slot for it (older ready intents go first), its folder is not
    /// held and no limit holds it; otherwise it becomes `Queued` for the
    /// scheduler. So it does when another agent's turn takes its plain folder
    /// before the new agent's first message: `folder_busy` is answered only
    /// to a chat message. A failed immediate start returns the error and
    /// leaves the intent `Complete` with `last_start_error` set. A gate that
    /// cannot read the store returns the store's error and leaves the intent
    /// `Complete`, with no start error.
    pub async fn send(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.send_now(id).await }).await
    }

    /// Body of [`Self::send`], run detached from the caller.
    pub(super) async fn send_now(&self, id: IntentId) -> Result<Intent, IntentError> {
        let starts = self.lock_starts().await;
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        if intent.state != IntentState::Complete {
            return Err(wrong_state_or_phase(&intent, "complete"));
        }
        let store = &self.inner.store;
        let now = Utc::now();
        // Decide as the scheduler would, with this intent queued last.
        let mut candidate = intent.clone();
        candidate.state = IntentState::Queued;
        candidate.queued_at = Some(now);
        let mut queued = store.queued_intents().await?;
        queued.push(candidate);
        let resolved = queue::resolved_ids(store).await?;
        if self.startable(&queued, &resolved).await?.now.contains(&id) {
            return self
                .start_reserved(intent)
                .await
                .map_err(|failure| failure.error);
        }
        self.save_queued(&mut intent, now).await?;
        drop(reservation);
        drop(starts);
        self.kick_scheduler();
        Ok(intent)
    }

    /// Saves a `Complete` intent as `Queued` at `queued_at`, with its `Send`
    /// version and no start error, as Send leaves an intent that cannot start
    /// now, and publishes it.
    pub(super) async fn save_queued(
        &self,
        intent: &mut Intent,
        queued_at: DateTime<Utc>,
    ) -> Result<(), IntentError> {
        intent.state = IntentState::Queued;
        intent.queued_at = Some(queued_at);
        intent.last_start_error = None;
        touch(intent);
        self.inner
            .store
            .save_intent_with_version(intent, &snapshot(intent, VersionAuthor::Send))
            .await?;
        self.publish_updated(intent);
        Ok(())
    }

    /// Which of `queued` may start now, as both the scheduler and Send decide
    /// it: first the program holds (`queue::apply_program_holds`: a held
    /// program's intents wait and take no slot, a probing program lets its
    /// oldest ready intent through), asked of no limit, so they hold with
    /// every limit off and with no monitor; `program_waiting` counts the
    /// intents a timed hold keeps waiting. Then `next_startable` with the
    /// held folders (no limits); with every limit off (or no monitor) that is
    /// all, and `waiting` is 0: the gate is not asked, so nothing in the
    /// limits can fail or hold a start. Else, when the gate has no hold on
    /// every intent, `next_startable` with the held folders, the gate's
    /// repositories and the intents of the programs the gate names (a plan
    /// hold: they take no slot), of which only the first while starts are
    /// spaced (so Send and the scheduler start the same, oldest intent); with
    /// a hold on every intent, none. `waiting` counts the ids of the first
    /// list that are not in the second. A gate that cannot read the store is
    /// the store's error, and nothing starts.
    pub(crate) async fn startable(
        &self,
        queued: &[Intent],
        resolved: &HashSet<IntentId>,
    ) -> Result<Startable, IntentError> {
        let running = queue::running_count(&self.inner.agents);
        let AgentDefaults {
            queue_limit: limit,
            limits,
            program: default_program,
            ..
        } = self.agent_defaults().await?;
        let mut held = self.held_folders().await?;
        let programs = self
            .inner
            .agents
            .programs()
            .map(|programs| programs.held_programs())
            .unwrap_or_default();
        let (open, program_waiting) = queue::apply_program_holds(
            queued,
            default_program,
            &programs,
            ready_to_start(resolved, &held),
        );
        let free = queue::next_startable(&open, resolved, running, limit, &held);
        let Some(monitor) = self.inner.agents.limits().filter(|_| !limits.is_off()) else {
            return Ok(Startable {
                now: free,
                waiting: 0,
                program_waiting,
            });
        };
        let gate = monitor.gate().await?;
        let mut now = if gate.all.is_empty() {
            // A repository whose disk is under the floor waits as a held
            // folder does: its intents take no slot.
            held.extend(gate.repos);
            // The same for a program a plan hold keeps waiting: its intents
            // (under the intent's own program, else the default) take no slot.
            let (mut open, _) = queue::apply_program_holds(
                queued,
                default_program,
                &programs,
                ready_to_start(resolved, &held),
            );
            open.retain(|i| {
                !gate
                    .programs
                    .contains(&i.program.unwrap_or(default_program))
            });
            queue::next_startable(&open, resolved, running, limit, &held)
        } else {
            Vec::new()
        };
        if limits.spaces_starts() {
            // One start, then a minute: the oldest ready intent is the one,
            // whoever asks, and the others count as waiting.
            now.truncate(1);
        }
        let waiting = free.iter().filter(|id| !now.contains(id)).count();
        Ok(Startable {
            now,
            waiting,
            program_waiting,
        })
    }

    /// Plain repositories the queue may not start an intent on now. Their
    /// agents work in the folder itself, so one intent has it at a time: a
    /// plain repository is held while a turn is in flight in it, or while
    /// one of its intents is `Sent` and that intent's agent is not closed.
    /// Resolving the intent or closing its agent frees the folder.
    pub(crate) async fn held_folders(&self) -> Result<HashSet<RepoId>, IntentError> {
        let store = &self.inner.store;
        let plain = store.plain_repo_ids().await?;
        if plain.is_empty() {
            return Ok(HashSet::new());
        }
        let mut held: HashSet<RepoId> = plain
            .iter()
            .copied()
            .filter(|&repo| self.inner.agents.folder_busy(repo))
            .collect();
        held.extend(store.held_plain_repo_ids().await?);
        Ok(held)
    }

    /// Starts the intent's agent now, from `Complete` (writing the `Send`
    /// version, as `send` does) or `Queued`. An intent already `Sent` is
    /// returned unchanged, so repeated or concurrent starts make one agent.
    /// Dependencies, the queue limit, held folders and the limits are not
    /// checked here: the scheduler and [`Self::send`] decide when to start.
    /// An intent whose plain folder another agent's turn takes before its
    /// agent's first message is returned `Queued` (a `Complete` one queued
    /// as `send` queues it), with no start error.
    pub async fn start(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.inner
            .tasks
            .run_detached(async move { svc.try_start(id).await })
            .await
            .map_err(|e| match e {
                DetachedError::Service(failure) => failure.error,
                DetachedError::Panicked | DetachedError::Cancelled => IntentError::Panicked,
            })
    }

    /// Runs [`Self::start`] inline (for the queue's scheduler, which already
    /// runs in its own task and catches panics per pass).
    pub(crate) async fn try_start(&self, id: IntentId) -> Result<Intent, StartFailure> {
        let _reservation = self.reserve(id).await;
        let intent = self.get(id).await?;
        match intent.state {
            IntentState::Sent => Ok(intent),
            IntentState::Complete | IntentState::Queued => self.start_reserved(intent).await,
            _ => Err(wrong_state_or_phase(&intent, "complete or queued").into()),
        }
    }

    /// The start itself; the caller holds the intent's reservation and has
    /// checked that it is `Complete` or `Queued`. In order: the agent's
    /// environment, the agent (its branch and worktree), its first message
    /// (the brief), the limits monitor told of the start (spacing counts
    /// from it), then the intent saved as `Sent`. On a failure the intent
    /// keeps its state, with the error in `last_start_error`; an agent
    /// already made is closed. A failure recorded so is logged here
    /// ([`IntentError::logged`]), at warn, or at debug when it is the error
    /// the intent has recorded already: a queued start that fails is tried
    /// again at every pass, and while another intent waits for a limit that
    /// is every sample.
    ///
    /// A first message refused with `FolderBusy` is no failed start: another
    /// agent's turn took the plain folder after the decision to start, so the
    /// folder is held. The agent is closed, and the intent waits `Queued`
    /// with no start error for the scheduler, which that turn's end wakes.
    /// So it does when the intent's program was held after the decision to
    /// start (or its probe is claimed by another start): nothing is made, and
    /// the hold's end wakes the scheduler.
    ///
    /// An open agent already attached to the intent (left by a start that
    /// stopped between creating it and saving `Sent`, or by a failed start
    /// whose agent could not be closed) blocks the start until it is closed,
    /// so an intent never has two agents. Closing it wakes the scheduler.
    pub(super) async fn start_reserved(&self, mut intent: Intent) -> Result<Intent, StartFailure> {
        #[cfg(feature = "test-util")]
        self.run_start_hook(intent.id);
        let open = self.inner.store.list_agents(false).await?;
        if let Some(attached) = open.iter().find(|a| a.intent_id == Some(intent.id)) {
            let message = format!(
                "agent {} is already attached to this intent; close it to start again",
                attached.name
            );
            if repeats_start_error(&intent, &message) {
                tracing::debug!(intent_id = %intent.id, agent_id = %attached.id, "not starting the intent: {message}");
            } else {
                tracing::warn!(intent_id = %intent.id, agent_id = %attached.id, "not starting the intent: {message}");
            }
            self.record_start_error(&mut intent, message.clone()).await;
            return Err(StartFailure::recorded(IntentError::Invalid(message)));
        }
        // The gate lives to the end of this function: after the intent's
        // save and any `discard_agent`, never only to the first message (a
        // container start's was given back before its clone).
        let (agent_id, _gate) = match self.launch_agent(&intent).await {
            Ok(started) => started,
            Err(
                waits @ (IntentError::Service(ServiceError::FolderBusy)
                | IntentError::ProgramHeld(_)),
            ) => {
                // By cause and class, as a refusal for a hold is always
                // logged (its sentence holds the program's name and the
                // hold's kind only); the intent starts when the cause ends.
                let cause = match waits {
                    IntentError::ProgramHeld(_) => PROGRAM_HELD_CLASS,
                    _ => "another agent's turn took the folder",
                };
                tracing::debug!(intent_id = %intent.id, "{cause}; the intent waits");
                if intent.state == IntentState::Complete {
                    self.save_queued(&mut intent, Utc::now()).await?;
                    self.kick_scheduler();
                }
                return Ok(intent);
            }
            Err(e) => {
                let message = agent_start_error(&e);
                let logged = e.logged();
                if repeats_start_error(&intent, &message) {
                    tracing::debug!(intent_id = %intent.id, "could not start the intent's agent: {logged}");
                } else {
                    tracing::warn!(intent_id = %intent.id, "could not start the intent's agent: {logged}");
                }
                self.record_start_error(&mut intent, message).await;
                return Err(StartFailure::recorded(e));
            }
        };
        if let Some(limits) = self.inner.agents.limits() {
            limits.note_start().await;
        }
        let mut sent = intent.clone();
        sent.state = IntentState::Sent;
        sent.agent_id = Some(agent_id);
        sent.sent_at = Some(Utc::now());
        sent.last_start_error = None;
        touch(&mut sent);
        let store = &self.inner.store;
        let saved = if intent.state == IntentState::Complete {
            // Sent straight from `Complete`: the Send version goes in with it.
            store
                .save_intent_with_version(&sent, &snapshot(&sent, VersionAuthor::Send))
                .await
                .map(|_version| ())
        } else {
            store.save_intent(&sent).await
        };
        if let Err(e) = saved {
            tracing::error!(intent_id = %intent.id, agent_id = %agent_id, "started an agent but could not save its intent: {e}");
            self.discard_agent(agent_id).await;
            self.record_start_error(
                &mut intent,
                format!("could not save the intent after starting its agent: {e}"),
            )
            .await;
            return Err(StartFailure::recorded(e.into()));
        }
        self.publish_updated(&sent);
        Ok(sent)
    }

    /// Creates the intent's agent and sends it the brief. On a repository
    /// with source control the agent works on `intent/<slug>` (or, if that
    /// branch or its worktree folder is taken, `intent/<slug>-<6 hex of the
    /// id>`) from the intent's base branch (else the repository's default
    /// branch). On a plain repository it works in the folder itself, on no
    /// branch, and no git runs; an intent there that names a base branch or
    /// has a feedback origin is `NeedsSourceControl`, before anything is made.
    /// With a `container` default isolation, an intent that starts from no
    /// branch of this computer gets a container agent instead, on
    /// `intent/<slug>` (or the suffixed name when a row of the repository,
    /// closed ones too, holds it); its refusal is the start's error and is
    /// never retried as a worktree. An agent whose first message is refused
    /// is closed again.
    ///
    /// The agent's environment is resolved once, after the plain-folder
    /// check (which runs no git and makes nothing, so a lasting setup error
    /// is not hidden behind the environment's) and before git runs or
    /// anything is made: while it does not resolve the start fails with
    /// `AgentEnvUnresolved`, and the environment resolved is the one the
    /// first message's turn is given.
    ///
    /// The program's start gate is taken first, on its shared side, and is
    /// returned with the agent's id: the caller drops it once the start has
    /// ended (the intent saved, or the agent discarded), so a change of the
    /// program's sign-in folder ([`AgentService::quiet_program`]) neither
    /// begins inside a start nor lets one resolve its environment under the
    /// old record and run under the new. Any earlier return drops it. A
    /// container start holds it across its environment only and gives it
    /// back before its clone (none is returned): it runs on the token, which
    /// such a change does not touch, and a clone can last ten minutes.
    pub(super) async fn launch_agent(
        &self,
        intent: &Intent,
    ) -> Result<(AgentId, Option<StartGate>), IntentError> {
        let repo = self
            .inner
            .store
            .get_repo(intent.repo_id)
            .await?
            .ok_or(IntentError::RepoNotFound)?;
        let in_place = repo.is_plain();
        if in_place && (intent.base_branch.is_some() || intent.feedback_origin().is_some()) {
            return Err(IntentError::NeedsSourceControl);
        }
        // The intent's program, else the runtime's default one, and the
        // isolation of its agent: the runtime's default, except an intent
        // from a branch of this computer, which is always a worktree agent.
        // The program is asked before the environment resolves and before
        // git runs, so a program that cannot run, or is held, makes nothing,
        // and asked a second time (`admit_again`) just before the agent is
        // made. With no program status connected nothing is refused.
        let defaults = self.inner.store.agent_defaults().await?;
        let program = intent.program.unwrap_or(defaults.program);
        let from_local_branch = intent.base_branch.is_some() || intent.feedback_origin().is_some();
        let isolation = intent_isolation(in_place, from_local_branch, defaults.isolation.default);
        let sandbox = intent_sandbox(isolation, defaults.isolation.sandbox.default);
        let gate = self.inner.agents.start_gate(program).await;
        let host_program = isolation != Isolation::Container
            && !sandbox.is_some_and(SandboxKind::runs_its_own_program);
        let mut claim = self.admit_start(program, host_program).await?;
        let env = self
            .inner
            .agents
            .agent_env(program)
            .await
            .map_err(env_refusal)?;
        #[cfg(feature = "test-util")]
        self.run_after_env_hook(intent.id).await;
        // Decision 182 (d): a container start's environment is resolved, so
        // its gate is given back before the clone.
        let gate = match isolation {
            Isolation::Container => {
                drop(gate);
                None
            }
            Isolation::Folder | Isolation::Worktree => Some(gate),
        };
        let base = if in_place {
            None
        } else {
            self.checked_base_branch(intent, &repo).await?
        };
        let place = match (isolation, sandbox) {
            (Isolation::Folder, None) => Place::Folder,
            (Isolation::Folder, Some(_)) => Place::SandboxedFolder,
            (Isolation::Worktree, None) => Place::Worktree,
            (Isolation::Worktree, Some(SandboxKind::StrandsBox)) => Place::SandboxedWorktree,
            (Isolation::Worktree, Some(SandboxKind::DockerSandboxes)) => Place::SandboxCopy {
                repository: repo.path.display().to_string(),
            },
            (Isolation::Container, _) => Place::Container,
        };
        let brief = brief::compose(intent, &self.dep_summaries(intent).await?, place);
        // Asked again: a hold made while the environment resolved stops the
        // start here, before anything is made.
        self.admit_again(program)?;
        let made = NewIntentAgent {
            repo: &repo,
            brief: &brief,
            base,
            program,
            isolation,
            sandbox,
            env: &env,
        };
        let agents = &self.inner.agents;
        let agent = self.create_intent_agent(intent, made).await?;
        // A probe's claim is bound to the agent it made, so another run's end
        // that counts nothing never frees it.
        if let Some(claim) = claim.as_mut() {
            claim.bind(agent.id);
        }
        if let Err(e) = agents
            .send_message_with(agent.id, brief.first_message, env)
            .await
        {
            self.discard_agent(agent.id).await;
            return Err(e.into());
        }
        // The first message is accepted: the claim stays until the agent's
        // run ends. Any earlier return drops it.
        if let Some(claim) = claim {
            claim.commit();
        }
        Ok((agent.id, gate))
    }

    /// Makes the agent of an intent's start as `made` says. A container
    /// agent's refusal is the start's error, its sentence unchanged: nothing
    /// retries it as a worktree.
    async fn create_intent_agent(
        &self,
        intent: &Intent,
        made: NewIntentAgent<'_>,
    ) -> Result<Agent, IntentError> {
        let NewIntentAgent {
            repo,
            brief,
            base,
            program,
            isolation,
            sandbox,
            env,
        } = made;
        let agents = &self.inner.agents;
        let options = |branch: Option<String>| CreateAgentOptions {
            branch,
            intent_id: Some(intent.id),
            system_prompt_append: Some(brief.system_append.clone()),
            base: base.clone(),
            program,
            // A folder agent is decided by `create_agent_at`, by the repository.
            isolation: if isolation == Isolation::Container {
                Isolation::Container
            } else {
                Isolation::Worktree
            },
            // The environment this start resolved: a container agent's check
            // and a sandboxed agent's sign-in check use it, so it is resolved
            // once.
            env: (isolation == Isolation::Container || sandbox.is_some()).then(|| env.clone()),
            sandbox,
        };
        let created = match isolation {
            Isolation::Folder => agents.create_agent_with(repo.id, options(None)).await,
            Isolation::Container => {
                // No host branch exists for a container agent, so git never
                // says a branch is taken: the rows are asked instead.
                let rows = self.inner.store.list_agents(true).await?;
                let held: Vec<&str> = rows
                    .iter()
                    .filter(|row| row.repo_id == repo.id)
                    .filter_map(|row| row.branch.as_deref())
                    .collect();
                let branch = container_intent_branch(&intent.slug, intent.id, &held)
                    .map_err(ServiceError::Git)?;
                agents
                    .create_agent_with(repo.id, options(Some(branch)))
                    .await
            }
            Isolation::Worktree => {
                let branch = git::branch_name_for_intent(&intent.slug);
                match agents
                    .create_agent_with(repo.id, options(Some(branch.clone())))
                    .await
                {
                    Err(ServiceError::Git(
                        GitError::BranchExists(_) | GitError::WorktreeExists(_),
                    )) => {
                        let hex = intent.id.0.simple().to_string();
                        let suffixed = format!("{branch}-{}", &hex[..BRANCH_SUFFIX_HEX]);
                        agents
                            .create_agent_with(repo.id, options(Some(suffixed)))
                            .await
                    }
                    other => other,
                }
            }
        };
        match created {
            Ok(agent) => Ok(agent),
            // What git said of a branch the user's repository holds is never
            // kept: the start error is a fixed sentence, the log a code.
            Err(ServiceError::Git(_)) if base.is_some() => {
                let e = IntentError::BaseBranchFailed;
                if repeats_start_error(intent, &agent_start_error(&e)) {
                    tracing::debug!(intent_id = %intent.id, code = e.code(), "the agent's worktree could not be made");
                } else {
                    tracing::warn!(intent_id = %intent.id, code = e.code(), "the agent's worktree could not be made");
                }
                Err(e)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// What starting an intent of `program` asks of the program: the first
    /// half's check that it can run, then its hold. `None`: no program
    /// status is connected, or the program is not probing; a probing
    /// program lets one start through, and its claim is returned, to be kept
    /// until the first message is accepted. A held program is
    /// `ProgramHeld` with the hold's sentence; a probe's start already in
    /// flight is `ProgramHeld` too, by class (it carries no sentence, and the
    /// start leaves the intent queued as a held program does).
    ///
    /// A start asks the hold twice: here, first, and again through
    /// [`Self::admit_again`] just before its agent is made.
    async fn admit_start(
        &self,
        program: AgentProgram,
        host_program: bool,
    ) -> Result<Option<ProbeClaim>, IntentError> {
        let Some(programs) = self.inner.agents.programs() else {
            return Ok(None);
        };
        // An agent that runs no program of this computer (in a container, or
        // in a sandbox that brings its own): its check is the plugin's state
        // (the binding), and the checks of its making ask the rest.
        let unusable = if host_program {
            programs.runnable(program).await.err()
        } else {
            programs.binding(program).err()
        };
        if let Some(unusable) = unusable {
            return Err(IntentError::ProgramUnavailable(unusable.for_start()));
        }
        match programs.admit(program, Use::Start) {
            Ok(Admit::Free) => Ok(None),
            Ok(Admit::Probe(claim)) => Ok(Some(claim)),
            Err(NotAdmitted::Held { sentence, .. }) => Err(IntentError::ProgramHeld(sentence)),
            Err(NotAdmitted::ProbeBusy) => {
                Err(IntentError::ProgramHeld(PROGRAM_HELD_CLASS.to_owned()))
            }
        }
    }

    /// The program's hold, asked a second time just before a start makes its
    /// agent. [`Self::admit_start`] asks first, but the environment then
    /// resolves (it can wait seconds on a vault or a command) and another
    /// run's end may hold the program meanwhile; asked again, that hold
    /// stops the start with nothing made. It asks as a message does
    /// (`Use::Message`), which takes no claim and changes nothing, so the
    /// probe's claim from the first ask is untouched (it frees itself when
    /// the start returns early). Nothing is asked with no program status
    /// connected.
    ///
    /// What still escapes: a hold made after this look, while the worktree
    /// is made or the first message is sent (`send_message_with` never asks
    /// the hold). That start goes on, as a running turn does, and only a
    /// refusal at the end of its run changes the hold.
    fn admit_again(&self, program: AgentProgram) -> Result<(), IntentError> {
        let Some(programs) = self.inner.agents.programs() else {
            return Ok(());
        };
        match programs.admit(program, Use::Message) {
            Ok(_) => Ok(()),
            Err(NotAdmitted::Held { sentence, .. }) => Err(IntentError::ProgramHeld(sentence)),
            Err(NotAdmitted::ProbeBusy) => {
                Err(IntentError::ProgramHeld(PROGRAM_HELD_CLASS.to_owned()))
            }
        }
    }

    /// The intent's base branch, once it is known to be a valid branch name
    /// that exists locally; `None` when the intent has none. Checked before
    /// anything is made, and never replaced by the default branch: a name
    /// that is not valid, or a branch that is gone, is `Invalid` with a fixed
    /// sentence. Nothing is fetched, and nothing git prints is kept.
    pub(super) async fn checked_base_branch(
        &self,
        intent: &Intent,
        repo: &Repo,
    ) -> Result<Option<String>, IntentError> {
        let Some(name) = &intent.base_branch else {
            return Ok(None);
        };
        let git_error = |e: GitError| IntentError::from(ServiceError::Git(e));
        if !git::is_valid_branch_name(&repo.path, name)
            .await
            .map_err(git_error)?
        {
            return Err(IntentError::Invalid(BASE_BRANCH_INVALID.into()));
        }
        if !git::branch_exists(&repo.path, name)
            .await
            .map_err(git_error)?
        {
            return Err(IntentError::Invalid(format!(
                "the base branch {name} no longer exists, so the intent cannot start from it"
            )));
        }
        Ok(Some(name.clone()))
    }

    /// Title, slug and current behavior of each accepted dependency's target.
    pub(super) async fn dep_summaries(
        &self,
        intent: &Intent,
    ) -> Result<Vec<DepSummary>, StoreError> {
        let mut deps = Vec::new();
        let targets = intent
            .content
            .depends_on
            .iter()
            .filter(|d| d.status == ItemStatus::Accepted)
            .filter_map(|d| d.intent_ref);
        for target in targets {
            if let Some(t) = self.inner.store.get_intent(target).await? {
                deps.push(DepSummary {
                    from_record: t.record_origin().is_some(),
                    slug: t.slug,
                    title: t.content.title,
                    current_behavior: t.content.current_behavior,
                });
            }
        }
        Ok(deps)
    }

    /// Closes the agent of a failed start (its worktree is kept, as for any
    /// closed agent). An agent whose turn already runs cannot be closed
    /// yet; it is closed in the background as soon as that turn ends.
    pub(crate) async fn discard_agent(&self, id: AgentId) {
        // Subscribed before the close, so the end of the turn cannot be missed.
        let live = self.inner.bus.subscribe(None).map(|s| s.live);
        match self.inner.agents.close_agent(id).await {
            Ok(()) => {}
            Err(
                ServiceError::TurnInProgress
                | ServiceError::DeliveryInProgress
                | ServiceError::SandboxCleaning,
            ) => match live {
                Ok(live) => {
                    tracing::warn!(agent_id = %id, "the agent of a failed start is busy; closing it when its turn ends");
                    let cancel = self.inner.tasks.child_token();
                    self.inner.tasks.spawn(close_after_turn(
                        self.inner.agents.clone(),
                        id,
                        live,
                        cancel,
                    ));
                }
                Err(e) => {
                    tracing::error!(agent_id = %id, "could not close the agent of a failed start: {e}");
                }
            },
            Err(e) => log_close_refused(id, &e),
        }
    }

    /// Saves `message` as the intent's `last_start_error`, leaving its state.
    /// The same error again (a queued start retried on every pass) is not
    /// written or published again.
    pub(super) async fn record_start_error(&self, intent: &mut Intent, message: String) {
        if repeats_start_error(intent, &message) {
            return;
        }
        intent.last_start_error = Some(message);
        touch(intent);
        match self.inner.store.save_intent(intent).await {
            Ok(()) => self.publish_updated(intent),
            Err(e) => {
                tracing::error!(intent_id = %intent.id, "could not record a start failure: {e}");
            }
        }
    }
}

/// What an intent's start makes its agent from.
struct NewIntentAgent<'a> {
    repo: &'a Repo,
    brief: &'a brief::Brief,
    /// The intent's base branch, checked (a worktree agent's).
    base: Option<String>,
    program: AgentProgram,
    isolation: Isolation,
    /// The sandbox of its agent ([`intent_sandbox`]).
    sandbox: Option<SandboxKind>,
    /// The environment the start resolved, which the first message is given.
    env: &'a AgentEnv,
}

/// An intent agent's sandbox: `default` for a folder or worktree agent, none
/// for a container agent.
pub(super) fn intent_sandbox(
    isolation: Isolation,
    default: Option<SandboxKind>,
) -> Option<SandboxKind> {
    match isolation {
        Isolation::Container => None,
        Isolation::Folder | Isolation::Worktree => default,
    }
}

/// The isolation of an intent's agent: a plain repository's works in its
/// folder; one from a branch of this computer (a base branch, or a feedback
/// intent) in a worktree; any other as `default`, a stored `folder` default
/// reading as `worktree`.
pub(super) fn intent_isolation(
    plain: bool,
    from_local_branch: bool,
    default: Isolation,
) -> Isolation {
    if plain {
        Isolation::Folder
    } else if from_local_branch || default == Isolation::Folder {
        Isolation::Worktree
    } else {
        default
    }
}

/// A container intent agent's branch, by [`IntentService::launch_agent`]'s own
/// rule for a taken branch, asked of the rows instead of git (a container
/// agent has no host branch): `intent/<slug>` when no agent row of the
/// repository, open or closed, holds it (`held`), else
/// `intent/<slug>-<the intent id's first BRANCH_SUFFIX_HEX hex>`; when both
/// are held, the [`GitError::BranchExists`] a host start meets on its second
/// try.
///
/// # Errors
///
/// `BranchExists` with the suffixed name, when both names are held.
pub(super) fn container_intent_branch(
    slug: &str,
    intent: IntentId,
    held: &[&str],
) -> Result<String, GitError> {
    let branch = git::branch_name_for_intent(slug);
    if !held.contains(&branch.as_str()) {
        return Ok(branch);
    }
    let hex = intent.0.simple().to_string();
    let suffixed = format!("{branch}-{}", &hex[..BRANCH_SUFFIX_HEX]);
    if held.contains(&suffixed.as_str()) {
        return Err(GitError::BranchExists(suffixed));
    }
    Ok(suffixed)
}

/// Closes an agent whose turn is running once that turn ends. `live` must
/// have been subscribed before the refused close, so the end of the turn
/// cannot be missed; without an event it tries again every [`CLOSE_RETRY`].
pub(crate) async fn close_after_turn(
    agents: AgentService,
    id: AgentId,
    mut live: broadcast::Receiver<Event>,
    cancel: CancellationToken,
) {
    loop {
        let turn_over = async {
            loop {
                match live.recv().await {
                    Ok(Event {
                        kind: EventKind::AgentUpdated(a),
                        ..
                    }) if a.id == id
                        && !matches!(a.state, AgentState::Working | AgentState::Quiet) =>
                    {
                        return;
                    }
                    Ok(_) => {}
                    Err(RecvError::Lagged(_)) => return,
                    // The bus is gone: fall back to the periodic retry.
                    Err(RecvError::Closed) => std::future::pending::<()>().await,
                }
            }
        };
        tokio::select! {
            () = cancel.cancelled() => return,
            _ = tokio::time::timeout(CLOSE_RETRY, turn_over) => {}
        }
        match agents.close_agent(id).await {
            Ok(()) => {
                tracing::info!(agent_id = %id, "closed the agent of a failed start");
                return;
            }
            Err(
                ServiceError::TurnInProgress
                | ServiceError::DeliveryInProgress
                | ServiceError::SandboxCleaning,
            ) => {}
            Err(e) => {
                log_close_refused(id, &e);
                return;
            }
        }
    }
}

/// Logs why the agent of a failed start could not be closed. A container
/// agent whose close is refused `undelivered_work` (work not delivered, or an
/// engine that could not say) is an expected answer: it stays open, and only
/// the fixed words and the code are logged, never the sentence. Any other
/// refusal is an error, logged by its class.
fn log_close_refused(id: AgentId, refused: &ServiceError) {
    match refused {
        ServiceError::Container(r) if r.code == crate::service::ContainerCode::UndeliveredWork => {
            // The refusal also answers an engine that could not say; the log
            // says only what is known: the close was refused, and its code.
            tracing::warn!(agent_id = %id, code = r.code.code(), "the close of the agent of a failed start was refused; it stays open");
        }
        other => {
            let logged = other.logged();
            tracing::error!(agent_id = %id, "could not close the agent of a failed start: {logged}");
        }
    }
}

/// A start that failed, as [`IntentService::try_start`] answers it.
pub(crate) struct StartFailure {
    pub(crate) error: IntentError,
    /// The start saved the error as the intent's `last_start_error` and
    /// logged it itself.
    pub(crate) recorded: bool,
}

impl StartFailure {
    fn recorded(error: IntentError) -> Self {
        StartFailure {
            error,
            recorded: true,
        }
    }
}

impl From<IntentError> for StartFailure {
    fn from(error: IntentError) -> Self {
        StartFailure {
            error,
            recorded: false,
        }
    }
}

impl From<StoreError> for StartFailure {
    fn from(e: StoreError) -> Self {
        IntentError::from(e).into()
    }
}

/// The start's error for an environment that could not be had. A program
/// held for what its sign-in is waits as any held program does: the intent
/// stays queued, by the kind of the refusal, and the probe's claim is
/// dropped uncommitted.
fn env_refusal(e: ServiceError) -> IntentError {
    match e {
        ServiceError::ProgramHeld(sentence) => IntentError::ProgramHeld(sentence),
        other => other.into(),
    }
}

/// The start error saved when an intent's agent could not be started.
pub(super) fn agent_start_error(e: &IntentError) -> String {
    format!("could not start the agent: {e}")
}

/// Whether `message` is the start error `intent` has recorded already.
pub(super) fn repeats_start_error(intent: &Intent, message: &str) -> bool {
    intent.last_start_error.as_deref() == Some(message)
}

/// What `next_startable` accepts of an intent besides the program holds: its
/// accepted dependencies are resolved and its folder is not held.
fn ready_to_start<'a>(
    resolved: &'a HashSet<IntentId>,
    held: &'a HashSet<RepoId>,
) -> impl Fn(&Intent) -> bool + 'a {
    move |i| queue::dependencies_resolved(i, resolved) && !held.contains(&i.repo_id)
}

/// `InvalidState` for an intent outside `expected_phase`: names the phase
/// for a draft, the state otherwise (phases only matter in Draft).
pub(super) fn wrong_state_or_phase(intent: &Intent, expected_phase: &'static str) -> IntentError {
    let draft = intent.state == IntentState::Draft;
    IntentError::InvalidState {
        expected: expected_phase,
        actual: intent.state,
        phase: draft.then(|| intent.phase.clone()),
    }
}

/// `Queued`, or `in the polishing phase (pass 2)` for a draft in a phase.
pub(super) fn state_text(actual: &IntentState, phase: &Option<Phase>) -> String {
    match phase {
        None => format!("{actual:?}"),
        Some(Phase::Polishing { pass }) => format!("in the polishing phase (pass {pass})"),
        Some(Phase::Questions) => "in the questions phase".into(),
        Some(Phase::Review) => "in the review phase".into(),
        Some(Phase::Failed { pass, .. }) => format!("in the failed phase (pass {pass})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_intent_s_agent_takes_the_default_except_from_a_branch_of_this_computer() {
        let rows = [
            (true, false, Isolation::Container, Isolation::Folder),
            (false, true, Isolation::Container, Isolation::Worktree),
            (false, false, Isolation::Container, Isolation::Container),
            (false, false, Isolation::Worktree, Isolation::Worktree),
            // A `folder` default stored by hand reads as a worktree.
            (false, false, Isolation::Folder, Isolation::Worktree),
        ];
        for (plain, from_local_branch, default, answer) in rows {
            assert_eq!(
                intent_isolation(plain, from_local_branch, default),
                answer,
                "plain {plain} from a local branch {from_local_branch} default {default:?}"
            );
        }
    }

    #[test]
    fn an_intent_agent_s_sandbox_is_the_default_unless_it_is_a_container() {
        use Isolation::*;
        use SandboxKind::*;
        assert_eq!(intent_sandbox(Worktree, Some(StrandsBox)), Some(StrandsBox));
        assert_eq!(
            intent_sandbox(Folder, Some(DockerSandboxes)),
            Some(DockerSandboxes)
        );
        assert_eq!(intent_sandbox(Container, Some(StrandsBox)), None);
        assert_eq!(intent_sandbox(Worktree, None), None);
    }

    #[test]
    fn a_container_intent_agent_s_branch_follows_the_rule_of_a_taken_branch() {
        let id = IntentId::new();
        let hex = &id.0.simple().to_string()[..BRANCH_SUFFIX_HEX];
        let suffixed = format!("intent/fix-login-{hex}");
        assert_eq!(
            container_intent_branch("fix-login", id, &[]).ok(),
            Some("intent/fix-login".to_owned())
        );
        // Another slug's branch holds nothing of this one's.
        assert_eq!(
            container_intent_branch(
                "fix-login",
                id,
                &["intent/fix-auth", "agent/earth-1a2b3c4d"]
            )
            .ok(),
            Some("intent/fix-login".to_owned())
        );
        assert_eq!(
            container_intent_branch("fix-login", id, &["intent/fix-login"]).ok(),
            Some(suffixed.clone())
        );
        assert!(matches!(
            container_intent_branch("fix-login", id, &["intent/fix-login", suffixed.as_str()]),
            Err(GitError::BranchExists(held)) if held == suffixed
        ));
    }
}
