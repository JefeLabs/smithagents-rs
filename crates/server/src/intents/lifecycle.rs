use super::*;

impl IntentService {
    pub async fn get(&self, id: IntentId) -> Result<Intent, IntentError> {
        self.inner
            .store
            .get_intent(id)
            .await?
            .ok_or(IntentError::NotFound)
    }

    pub async fn list(&self, filter: IntentFilter) -> Result<Vec<Intent>, IntentError> {
        Ok(self.inner.store.list_intents(filter).await?)
    }

    pub async fn list_page(
        &self,
        filter: IntentFilter,
        after: Option<(DateTime<Utc>, IntentId)>,
        limit: u32,
    ) -> Result<Vec<Intent>, IntentError> {
        Ok(self
            .inner
            .store
            .list_intents_page(filter, after, limit)
            .await?)
    }

    pub async fn versions(&self, id: IntentId) -> Result<Vec<IntentVersion>, IntentError> {
        self.get(id).await?;
        Ok(self.inner.store.list_versions(id).await?)
    }

    /// Creates a draft from a chat or text seed and starts polish pass 1.
    pub async fn create(&self, req: CreateIntentRequest) -> Result<Intent, IntentError> {
        self.create_with(req, CreateExtras::default()).await
    }

    /// [`Self::create`], with what the daemon's own callers (Submit) add to
    /// the new intent: its base branch and origin are stored with it, and
    /// its fixed items are in its content from the first version on. A
    /// fixed dependency on an intent that does not exist is `Invalid`; on
    /// one in another repository, `DependencyCrossRepo`.
    pub async fn create_with(
        &self,
        req: CreateIntentRequest,
        extras: CreateExtras,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.create_now(req, extras).await })
            .await
    }

    /// Runs [`Self::create_with`] inline when the caller already executes inside
    /// a detached [`TaskScope`] task (avoiding a redundant spawn).
    pub(crate) async fn create_inline(
        &self,
        req: CreateIntentRequest,
        extras: CreateExtras,
    ) -> Result<Intent, IntentError> {
        self.create_now(req, extras).await
    }

    /// Body of [`Self::create_with`], run detached from the caller.
    pub(super) async fn create_now(
        &self,
        req: CreateIntentRequest,
        extras: CreateExtras,
    ) -> Result<Intent, IntentError> {
        let store = &self.inner.store;
        let (repo_id, seed) = match req.seed {
            SeedInput::Chat {
                agent_id,
                from_seq,
                to_seq,
            } => {
                let agent = store
                    .get_agent(agent_id)
                    .await?
                    .ok_or(IntentError::AgentNotFound)?;
                let messages = load_messages(store, agent_id, from_seq, to_seq).await?;
                let text = seed_from_transcript(&messages, from_seq, to_seq, MAX_SEED_BYTES)
                    .map_err(|e| match e {
                        SeedError::Empty => {
                            IntentError::Invalid("no user or assistant messages in range".into())
                        }
                        SeedError::BadRange => {
                            IntentError::Invalid("from_seq is greater than to_seq".into())
                        }
                    })?;
                let source = SeedSource::Chat {
                    agent_id,
                    session_id: agent.harness_session_id.clone(),
                    from_seq,
                    to_seq,
                };
                (
                    req.repo_id.unwrap_or(agent.repo_id),
                    Seed {
                        source,
                        text,
                        kind: req.kind,
                    },
                )
            }
            SeedInput::Text(text) => {
                let repo_id = req.repo_id.ok_or_else(|| {
                    IntentError::Invalid("a repository is required for a text seed".into())
                })?;
                if text.trim().is_empty() {
                    return Err(IntentError::Invalid("seed text is empty".into()));
                }
                // A chat seed is cut to this size; typed text is refused instead.
                if text.len() > MAX_SEED_BYTES {
                    return Err(IntentError::Invalid(format!(
                        "seed text must be at most {MAX_SEED_BYTES} bytes"
                    )));
                }
                (
                    repo_id,
                    Seed {
                        source: SeedSource::Text,
                        text,
                        kind: req.kind,
                    },
                )
            }
        };
        store
            .get_repo(repo_id)
            .await?
            .ok_or(IntentError::RepoNotFound)?;
        let CreateExtras {
            base_branch,
            origin,
            fixed_criteria,
            fixed_dependency,
        } = extras;
        let depends_on = match fixed_dependency {
            None => vec![],
            Some(target) => {
                let other = store.get_intent(target).await?.ok_or_else(|| {
                    IntentError::Invalid("the intent this one depends on does not exist".into())
                })?;
                if other.repo_id != repo_id {
                    return Err(IntentError::DependencyCrossRepo);
                }
                vec![fixed_item(other.content.title, Some(target))]
            }
        };

        let id = IntentId::new();
        let now = Utc::now();
        let content = Content {
            title: DEFAULT_TITLE.into(),
            kind: seed.kind.unwrap_or(IntentKind::Task),
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: fixed_criteria
                .into_iter()
                .map(|text| fixed_item(text, None))
                .collect(),
            stories: vec![],
            depends_on,
        };
        let intent = Intent {
            id,
            repo_id,
            slug: self.provisional_slug(repo_id, id).await?,
            state: IntentState::Draft,
            phase: Phase::Polishing { pass: 1 },
            seed,
            content: content.clone(),
            agent_id: None,
            created_at: now,
            updated_at: now,
            queued_at: None,
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch,
            origin,
            program: None,
        };
        let first = IntentVersion {
            intent_id: id,
            version: 1,
            author: VersionAuthor::Seed,
            content,
            at: now,
        };
        store.insert_intent(&intent, &first).await?;
        self.inner
            .bus
            .publish(EventKind::IntentCreated(intent.clone()));
        self.start_polish(id, 1);
        Ok(intent)
    }

    pub async fn update(&self, id: IntentId, patch: Patch) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.update_now(id, patch).await })
            .await
    }

    pub(super) async fn update_now(
        &self,
        id: IntentId,
        patch: Patch,
    ) -> Result<Intent, IntentError> {
        let _reservation = self.reserve(id).await;
        let store = &self.inner.store;
        let mut intent = self.get(id).await?;
        match intent.state {
            IntentState::Draft => {
                if matches!(intent.phase, Phase::Polishing { .. }) {
                    return Err(IntentError::Polishing);
                }
            }
            IntentState::Complete => {}
            actual => {
                return Err(IntentError::InvalidState {
                    expected: "draft or complete",
                    actual,
                    phase: None,
                })
            }
        }
        // Validate everything before touching the intent.
        let title = match patch.title {
            Some(t) => {
                let t = t.trim().to_string();
                if t.is_empty() || t.chars().count() > TITLE_MAX {
                    return Err(IntentError::Invalid(format!(
                        "title must be 1 to {TITLE_MAX} characters"
                    )));
                }
                Some(t)
            }
            None => None,
        };
        if patch
            .current_behavior
            .as_ref()
            .is_some_and(|b| b.chars().count() > BEHAVIOR_MAX)
        {
            return Err(IntentError::Invalid(format!(
                "current behavior must be at most {BEHAVIOR_MAX} characters"
            )));
        }
        let new_repo = patch.repo_id.filter(|r| *r != intent.repo_id);
        // A fixed dependency (which a move would clear) is on an intent of
        // this repository; checked first, origin or not.
        if new_repo.is_some() && intent.content.depends_on.iter().any(|d| d.fixed) {
            return Err(IntentError::FixedDependency);
        }
        // Its agent starts from a branch of this repository that holds its
        // files: in another repository that branch is not there, or is not
        // the same.
        if new_repo.is_some() && intent.feedback_origin().is_some() {
            return Err(IntentError::EvidenceInRepo);
        }
        if title.is_none()
            && new_repo.is_none()
            && patch.kind.is_none()
            && patch.current_behavior.is_none()
        {
            return Ok(intent);
        }
        if let Some(repo_id) = new_repo {
            store
                .get_repo(repo_id)
                .await?
                .ok_or(IntentError::RepoNotFound)?;
            // Keep the slug unless the new repository already uses it.
            if store.slug_exists(repo_id, &intent.slug).await? {
                intent.slug = self.free_slug(repo_id, &intent.slug, "").await?;
            }
            intent.repo_id = repo_id;
            // Dependencies must live in the same repository.
            intent.content.depends_on.clear();
        }
        if let Some(t) = title {
            intent.content.title = t;
        }
        if let Some(k) = patch.kind {
            intent.content.kind = k;
            // Pass 1 (and its retry) keeps the seed's kind, so the user's
            // choice must land there too.
            intent.seed.kind = Some(k);
        }
        if let Some(b) = patch.current_behavior {
            intent.content.current_behavior = b;
        }
        recompute_state(&mut intent);
        touch(&mut intent);
        store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(intent)
    }

    /// Sets the intent's program (`None`: the runtime's default one) while it
    /// is a draft that is not being polished, Complete or Queued; else
    /// `InvalidState`. Publishes the intent and wakes the scheduler (a Queued
    /// intent that waited on a program is tried again). A polish pass is not
    /// the intent's: it runs under the runtime's default program.
    pub async fn set_program(
        &self,
        id: IntentId,
        program: Option<AgentProgram>,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.set_program_now(id, program).await })
            .await
    }

    pub(super) async fn set_program_now(
        &self,
        id: IntentId,
        program: Option<AgentProgram>,
    ) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        match intent.state {
            IntentState::Draft => {
                if matches!(intent.phase, Phase::Polishing { .. }) {
                    return Err(IntentError::Polishing);
                }
            }
            IntentState::Complete | IntentState::Queued => {}
            actual => {
                return Err(IntentError::InvalidState {
                    expected: "draft, complete or queued",
                    actual,
                    phase: None,
                })
            }
        }
        if intent.program != program {
            intent.program = program;
            touch(&mut intent);
            self.inner.store.save_intent(&intent).await?;
            self.publish_updated(&intent);
        }
        drop(reservation);
        self.kick_scheduler();
        Ok(intent)
    }

    /// Accepts, edits or drops one item. Valid in a draft's review phase and
    /// in a complete intent (a changed decision reopens or keeps it). A
    /// fixed item cannot be edited or dropped (`Invalid`); accepting it
    /// again changes nothing.
    pub async fn review(
        &self,
        id: IntentId,
        item_id: ItemId,
        action: ReviewAction,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.review_now(id, item_id, action).await })
            .await
    }

    /// Body of [`Self::review`], run detached from the caller.
    pub(super) async fn review_now(
        &self,
        id: IntentId,
        item_id: ItemId,
        action: ReviewAction,
    ) -> Result<Intent, IntentError> {
        let _reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        let open = match intent.state {
            IntentState::Draft => intent.phase == Phase::Review,
            IntentState::Complete => true,
            _ => false,
        };
        if !open {
            return Err(wrong_state_or_phase(&intent, "the review phase"));
        }
        let c = &intent.content;
        let fixed = c
            .preconditions
            .iter()
            .chain(&c.criteria)
            .chain(&c.stories)
            .chain(&c.depends_on)
            .any(|i| i.id == item_id && i.fixed);
        if fixed {
            return match action {
                ReviewAction::Accept => Ok(intent),
                ReviewAction::Edit(_) | ReviewAction::Drop => {
                    Err(IntentError::Invalid(FIXED_ITEM.into()))
                }
            };
        }
        let text = match &action {
            ReviewAction::Edit(t) => {
                let t = t.trim();
                if t.is_empty() || t.chars().count() > ITEM_MAX {
                    return Err(IntentError::Invalid(format!(
                        "text must be 1 to {ITEM_MAX} characters"
                    )));
                }
                Some(t.to_string())
            }
            _ => None,
        };
        let is_dep = intent.content.depends_on.iter().any(|d| d.id == item_id);
        // Held until the save below (see `Inner::dependencies`).
        let _confirming = if is_dep && !matches!(action, ReviewAction::Drop) {
            let guard = self.inner.dependencies.lock().await;
            let target = intent
                .content
                .depends_on
                .iter()
                .find(|d| d.id == item_id)
                .and_then(|d| d.intent_ref);
            self.check_dependency(&intent, target).await?;
            Some(guard)
        } else {
            None
        };
        let c = &mut intent.content;
        let item = c
            .preconditions
            .iter_mut()
            .chain(c.criteria.iter_mut())
            .chain(c.stories.iter_mut())
            .chain(c.depends_on.iter_mut())
            .find(|i| i.id == item_id)
            .ok_or_else(|| IntentError::Invalid("unknown item".into()))?;
        match (action, text) {
            (ReviewAction::Accept, _) => item.status = ItemStatus::Accepted,
            (ReviewAction::Drop, _) => item.status = ItemStatus::Dropped,
            (ReviewAction::Edit(_), t) => {
                item.text = t.unwrap_or_default();
                item.edited = true;
                item.status = ItemStatus::Accepted;
            }
        }
        recompute_state(&mut intent);
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(intent)
    }

    /// A dependency about to be confirmed: the target must still exist, be in
    /// the intent's repository, and not close a cycle with the confirmed edges.
    pub(super) async fn check_dependency(
        &self,
        intent: &Intent,
        target: Option<IntentId>,
    ) -> Result<(), IntentError> {
        let target =
            target.ok_or_else(|| IntentError::Invalid("dependency has no target".into()))?;
        let other = self
            .inner
            .store
            .get_intent(target)
            .await?
            .ok_or_else(|| IntentError::Invalid("the dependency no longer exists".into()))?;
        if other.repo_id != intent.repo_id {
            return Err(IntentError::DependencyCrossRepo);
        }
        let same_repo = self
            .inner
            .store
            .list_intents(IntentFilter {
                state: None,
                repo_id: Some(intent.repo_id),
            })
            .await?;
        let edges: HashMap<IntentId, Vec<IntentId>> = same_repo
            .into_iter()
            .filter(|o| o.id != intent.id)
            .filter_map(|o| {
                let confirmed: Vec<IntentId> = o
                    .content
                    .depends_on
                    .iter()
                    .filter(|d| d.status == ItemStatus::Accepted)
                    .filter_map(|d| d.intent_ref)
                    .collect();
                (!confirmed.is_empty()).then_some((o.id, confirmed))
            })
            .collect();
        if would_create_cycle(&edges, intent.id, target) {
            return Err(IntentError::DependencyCycle);
        }
        Ok(())
    }

    /// Records the answer to one steering question; only in the questions
    /// phase. The answer that closes the last open question also moves the
    /// intent to `Polishing{pass: 2}` in the same store write, under the
    /// reservation, so exactly one caller starts pass 2.
    pub async fn answer(
        &self,
        id: IntentId,
        question_id: QuestionId,
        answer: AnswerInput,
    ) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.answer_now(id, question_id, answer).await })
            .await
    }

    /// Body of [`Self::answer`], run detached from the caller.
    pub(super) async fn answer_now(
        &self,
        id: IntentId,
        question_id: QuestionId,
        answer: AnswerInput,
    ) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        if intent.phase != Phase::Questions || intent.state != IntentState::Draft {
            return Err(wrong_state_or_phase(&intent, "the questions phase"));
        }
        let question = intent
            .content
            .questions
            .iter_mut()
            .find(|q| q.id == question_id)
            .ok_or_else(|| IntentError::Invalid("unknown question".into()))?;
        if question.answer != Answer::Unanswered {
            return Err(IntentError::AlreadyAnswered);
        }
        question.answer = match answer {
            AnswerInput::Skip => Answer::Skipped,
            AnswerInput::Option(option_id) => {
                if !question.options.iter().any(|o| o.id == option_id) {
                    return Err(IntentError::Invalid("unknown option".into()));
                }
                Answer::Option { option_id }
            }
        };
        let start_pass2 = intent.content.questions_open() == 0;
        if start_pass2 {
            intent.phase = Phase::Polishing { pass: 2 };
        }
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        drop(reservation);
        if start_pass2 {
            self.start_polish(id, 2);
        }
        Ok(intent)
    }

    /// Re-runs the pass recorded in `Phase::Failed`.
    pub async fn retry_polish(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.retry_polish_now(id).await })
            .await
    }

    /// Body of [`Self::retry_polish`], run detached from the caller.
    pub(super) async fn retry_polish_now(&self, id: IntentId) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        let pass = match (intent.state, &intent.phase) {
            (IntentState::Draft, Phase::Failed { pass: 2, .. }) => 2,
            (IntentState::Draft, Phase::Failed { .. }) => 1,
            (IntentState::Draft, Phase::Polishing { .. }) => return Err(IntentError::Polishing),
            _ => return Err(wrong_state_or_phase(&intent, "a failed polish")),
        };
        intent.phase = Phase::Polishing { pass };
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        drop(reservation);
        self.start_polish(id, pass);
        Ok(intent)
    }

    /// For daemon start, before anything else runs: every intent still in
    /// `Polishing` lost its job with the previous daemon and becomes
    /// `Failed`, ready for a retry. Returns how many were changed.
    pub async fn recover(&self) -> Result<u64, IntentError> {
        let mut changed = 0;
        for (id, pass) in self.inner.store.polishing_intent_ids().await? {
            if self
                .record_failure(id, pass, RESTART_MESSAGE.into())
                .await?
            {
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// Changes what an idea intent's origin records about its package
    /// (what "Open pull request" and "Create implementation intent" made)
    /// under the intent's reservation, then saves and publishes the intent;
    /// nothing else of it changes. `Invalid` for an intent that is not an
    /// idea package.
    pub async fn update_idea(
        &self,
        id: IntentId,
        change: impl FnOnce(&mut IdeaPackage),
    ) -> Result<Intent, IntentError> {
        let _reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        let idea = intent
            .feedback_origin_mut()
            .and_then(|origin| origin.idea.as_mut())
            .ok_or_else(|| IntentError::Invalid("this intent is not an idea package".into()))?;
        change(idea);
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(intent)
    }

    /// Marks a `Sent` intent `Resolved` (whatever its agent is doing), which
    /// may let intents depending on it start.
    pub async fn resolve(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.resolve_now(id).await })
            .await
    }

    /// Body of [`Self::resolve`], run detached from the caller.
    pub(super) async fn resolve_now(&self, id: IntentId) -> Result<Intent, IntentError> {
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        if intent.state != IntentState::Sent {
            return Err(wrong_state_or_phase(&intent, "sent"));
        }
        intent.state = IntentState::Resolved;
        intent.resolved_at = Some(Utc::now());
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        drop(reservation);
        self.kick_scheduler();
        Ok(intent)
    }

    /// The stored agent defaults (see [`Store::agent_defaults`]), with a
    /// stored model that is not a model name reported as absent: the app's
    /// whole-record save sends it back, which then writes it away instead of
    /// being refused with 400 `invalid_model`. A run still reads the stored
    /// value itself (and logs it once).
    pub async fn agent_defaults(&self) -> Result<AgentDefaults, IntentError> {
        let defaults = self.inner.store.agent_defaults().await?;
        Ok(reported_without_bad_models(defaults))
    }

    /// Stores the agent defaults, has the limits monitor publish its status
    /// at once, and wakes the scheduler (a limit turned off starts the
    /// intents it held without waiting for a sample). A queue limit or a
    /// limit of 0 is stored as none (off); a queue limit above
    /// [`QUEUE_LIMIT_MAX`], or a limit outside its range, is `Invalid`, a
    /// program's model that is not a model name is `InvalidModel`, and
    /// nothing is stored. The record is replaced whole. Returns what was
    /// stored.
    pub async fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> Result<AgentDefaults, IntentError> {
        self.put_agent_defaults(defaults.into()).await
    }

    /// [`set_agent_defaults`](Self::set_agent_defaults) for a request's
    /// record: the queue limit and the limits are replaced whole (a body
    /// without `limits` turns every limit off), and the program and the
    /// programs' models and efforts each only when the request has them,
    /// else what is stored stays. Its read of what is stored and its write
    /// are one step: two saves at once never lose one's settings.
    pub async fn put_agent_defaults(
        &self,
        request: AgentDefaultsRequest,
    ) -> Result<AgentDefaults, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            let queue_limit = request.queue_limit.filter(|&n| n > 0);
            if queue_limit.is_some_and(|n| n > QUEUE_LIMIT_MAX) {
                return Err(IntentError::Invalid(format!(
                    "queue limit must be 0 to {QUEUE_LIMIT_MAX} (0 or none means no limit)"
                )));
            }
            let limits = request.limits.validated().map_err(IntentError::Invalid)?;
            // A model given is a model name, in every program, whichever
            // one runs; one that stays as stored was checked when it came.
            if let Some(given) = &request.programs {
                let named = |p: AgentProgram| given.of(p).model.as_deref();
                if AgentProgram::ALL
                    .into_iter()
                    .filter_map(named)
                    .any(|model| !is_model_name(model))
                {
                    return Err(IntentError::InvalidModel);
                }
            }
            if let Some(isolation) = &request.isolation {
                if isolation.default == Isolation::Folder {
                    return Err(IntentError::InvalidIsolation);
                }
                if !isolation.container.is_valid() {
                    return Err(IntentError::InvalidIsolationSettings);
                }
                if let Some(sandbox) = &isolation.sandbox {
                    svc.sandbox_refusal(sandbox)?;
                }
            }
            // The read of what is stored and the write are one step: a save
            // that leaves a member out never writes back what another save
            // replaced meanwhile.
            let saving = svc.inner.agent_defaults.lock().await;
            // The program, each program's model and effort and the
            // isolation: as given, and what is stored for the one a request
            // leaves out.
            let (program, programs, isolation) =
                match (request.program, request.programs, request.isolation) {
                    // Nothing is read when the isolation brings its sandbox.
                    (Some(program), Some(programs), Some(isolation))
                        if isolation.sandbox.is_some() =>
                    {
                        (
                            program,
                            programs,
                            isolation.into_settings(&IsolationSettings::default()),
                        )
                    }
                    (program, programs, isolation) => {
                        let stored = svc.inner.store.agent_defaults().await?;
                        let isolation = match isolation {
                            Some(given) => given.into_settings(&stored.isolation),
                            None => stored.isolation,
                        };
                        (
                            program.unwrap_or(stored.program),
                            programs.unwrap_or(stored.programs),
                            isolation,
                        )
                    }
                };
            let defaults = AgentDefaults {
                queue_limit,
                limits,
                program,
                programs,
                isolation,
            };
            svc.inner
                .store
                .set_setting(AGENT_DEFAULTS_KEY, &defaults)
                .await?;
            drop(saving);
            if let Some(limits) = svc.inner.agents.limits() {
                limits.refresh().await;
            }
            svc.kick_scheduler();
            // What is stored stays as it is (a model kept from before is
            // written away by a save that carries `programs`); the answer
            // reports what a read of the defaults reports.
            Ok(reported_without_bad_models(defaults))
        })
        .await
    }

    /// `Err` with the first rule `sandbox` breaks. A route may not name a
    /// program's sign-in or folder variable: the programs' own rules say
    /// which, and with no programs service Claude Code's do.
    fn sandbox_refusal(&self, sandbox: &SandboxSettings) -> Result<(), IntentError> {
        let rule = match self.inner.agents.programs() {
            Some(programs) => {
                let rules = programs.rules();
                refusal(sandbox, |name| rules.program_of(name).is_some())
            }
            None => refusal(sandbox, |name| assigns_sign_in(&CLAUDE_CODE_SIGN_IN, name)),
        };
        rule.map_or(Ok(()), |rule| {
            Err(IntentError::InvalidSandboxSettings(rule))
        })
    }

    pub(super) fn publish_updated(&self, intent: &Intent) {
        self.inner
            .bus
            .publish(EventKind::IntentUpdated(intent.clone()));
    }
}

/// `defaults` as the API reports them: a program's stored model that is not a
/// model name is reported as absent. The stored record is not touched.
fn reported_without_bad_models(mut defaults: AgentDefaults) -> AgentDefaults {
    let settings = &mut defaults.programs;
    for model in [
        &mut settings.claude_code.model,
        &mut settings.agy.model,
        &mut settings.codex.model,
    ] {
        if model.as_deref().is_some_and(|m| !is_model_name(m)) {
            *model = None;
        }
    }
    defaults
}

pub(super) async fn load_messages(
    store: &Store,
    agent_id: AgentId,
    from_seq: Option<u64>,
    to_seq: Option<u64>,
) -> Result<Vec<smithagents_core::agent::ChatMessage>, StoreError> {
    if let (Some(f), Some(t)) = (from_seq, to_seq) {
        if f > t {
            return Ok(Vec::new());
        }
    }
    store
        .list_messages_range(
            agent_id,
            from_seq,
            to_seq,
            Some(&[Role::User, Role::Assistant]),
            None,
        )
        .await
}

/// An item the daemon sets (see [`CreateExtras`]): accepted, and kept as it
/// is by polish and review.
pub(super) fn fixed_item(text: String, intent_ref: Option<IntentId>) -> Item {
    Item {
        id: ItemId::new(),
        text,
        status: ItemStatus::Accepted,
        edited: false,
        intent_ref,
        fixed: true,
    }
}

/// The intent's current content as a version by `author`; the store numbers it.
pub(super) fn snapshot(intent: &Intent, author: VersionAuthor) -> IntentVersion {
    IntentVersion {
        intent_id: intent.id,
        version: 0,
        author,
        content: intent.content.clone(),
        at: intent.updated_at,
    }
}

/// `Complete` iff everything is decided, else `Draft`; other states stay.
pub(super) fn recompute_state(intent: &mut Intent) {
    if matches!(intent.state, IntentState::Draft | IntentState::Complete) {
        intent.state = if intent.is_complete_content() {
            IntentState::Complete
        } else {
            IntentState::Draft
        };
    }
}

/// Sets `updated_at` to now, and strictly after its previous value, so the
/// updates published for one intent are ordered in time even on a coarse clock.
pub(super) fn touch(intent: &mut Intent) {
    let now = Utc::now();
    intent.updated_at = if now > intent.updated_at {
        now
    } else {
        intent.updated_at + TimeDelta::microseconds(1)
    };
}

/// `base` for 1, else `base-n` with `base` shortened so the result stays
/// within the slug limit (`base` is a `slugify` result, so ASCII).
pub(super) fn numbered_slug(base: &str, n: u32) -> String {
    if n <= 1 {
        return base.to_string();
    }
    let suffix = format!("-{n}");
    let keep = SLUG_MAX.saturating_sub(suffix.len()).min(base.len());
    let stem = base[..keep].trim_end_matches('-');
    let stem = if stem.is_empty() { "intent" } else { stem };
    format!("{stem}{suffix}")
}
