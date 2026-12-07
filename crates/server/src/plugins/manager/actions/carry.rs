//! Carrying out an approved run: one of its plugin's four places, the plan
//! asked for again and compared with the approved one, the approved
//! requests sent in order on the daemon's own send, the plugin's
//! completion, and the syncs the run asks for. A run of an action bound to
//! a command runs its approved command line instead, made again and
//! compared first unless the action is local ([`Run::carry_command`]).
//!
//! What is sent is the stored plan to send, byte for byte, and only when
//! the plan asked for again sends the same; never the second plan's own
//! requests. `requests_sent` is saved before each request is handed to the
//! HTTP client, so the store never knows of fewer requests than left: a
//! request whose count cannot be saved is not sent.
//!
//! Every change of the run holds `transitions` for its read-change-save,
//! and none holds it across a call into the plugin or a request. A run
//! that is `running` is changed by its carrying-out alone: approving and
//! cancelling refuse it under the same lock.

use std::collections::BTreeSet;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use futures::FutureExt;
use serde_json::Value;
use smithagents_core::action::{RunOutcome, RunPlan, RunState, StepKind, MAX_MESSAGE_BYTES};
use smithagents_core::event::EventKind;
use smithagents_core::ids::ActionRunId;
use smithagents_core::plugin::ResourceItem;
use smithagents_plugin_host::{CallError, CallPurpose};
use smithagents_plugin_protocol::text::ELLIPSIS;
use smithagents_plugin_protocol::{
    ActionDecl, ActionOutcome, ActionRequest, Effect, HttpError, HttpResponse, PluginError,
};

use super::command::{self, Ended};
use super::life;
use super::plan::{self, could_not_be_sent, Planned};
use super::{end, hold_plan, step, within_bounds, ActionsState, NothingDone};
use crate::plugins::manager::{clean_message, Inner, Managed, ManagerError, PluginBackend};
use crate::plugins::settings;
use crate::store::{PlanToSend, RunRecord, StoreError};

/// An approved run that holds no plan of requests: none the daemon makes.
const NO_PLAN: &str = "the daemon holds no plan to send for this run; nothing was sent";

/// One run counted busy, or one start while it plans: it raises the count
/// as it is made, and lowers it once as it drops, whatever ends the run, a
/// panic included, or a task dropped before it first ran. A run's is also
/// what says a task carries the run ([`ActionsState::is_carried`]): it is
/// one holder of the run from here until the guard drops, and the run is
/// carried while any guard holds it.
pub(super) struct Busy {
    inner: Arc<Inner>,
    /// The run carried; none for a start that is planning.
    run: Option<ActionRunId>,
}

impl Busy {
    /// For the run `run`, approved and saved. The caller holds
    /// `transitions`, so that no sweep reads the run as approved before a
    /// task is known to carry it.
    fn raised(inner: Arc<Inner>, run: ActionRunId) -> Busy {
        inner.actions.hold_carried(run);
        inner.actions.busy.send_modify(|n| *n += 1);
        Busy {
            inner,
            run: Some(run),
        }
    }

    /// For a start, for as long as it plans its runs.
    pub(super) fn planning(inner: Arc<Inner>) -> Busy {
        inner.actions.busy.send_modify(|n| *n += 1);
        Busy { inner, run: None }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        if let Some(run) = self.run {
            self.inner.actions.let_go_carried(run);
        }
        self.inner
            .actions
            .busy
            .send_modify(|n| *n = n.saturating_sub(1));
    }
}

/// One run that holds one of its plugin's places, counted as running from
/// the moment it took the place, before it is asked whether the daemon
/// stops, so that a shutdown begun meanwhile waits for it. It lowers the
/// count once as it drops, whatever ends the run.
struct Placed<'a>(&'a ActionsState);

impl Placed<'_> {
    fn raised(actions: &ActionsState) -> Placed<'_> {
        actions.running.send_modify(|n| *n += 1);
        Placed(actions)
    }
}

impl Drop for Placed<'_> {
    fn drop(&mut self) {
        self.0.running.send_modify(|n| *n = n.saturating_sub(1));
    }
}

/// Counts `run`, approved and saved, busy, and carries it out on a task of
/// its own ([`carry_out`]). The count's guard is made here and moved into
/// the task, so that even a task dropped before it first runs lowers it.
/// The caller holds `transitions` ([`Busy::raised`]).
pub(super) fn carry_out_detached(inner: &Arc<Inner>, run: ActionRunId) {
    let busy = Busy::raised(Arc::clone(inner), run);
    tokio::spawn(carry_out(Arc::clone(inner), run, busy));
}

/// Carries out the approved run `run`, as the module says. It alone gives
/// back the place the run takes, and `busy`, held to its end, lowers the
/// count its approval raised, each once, whatever ended the run: an ending,
/// a cancel while it waited, a store that failed, or a panic. A panic is
/// logged by the run's id only, and the run, left in flight as it was last
/// stored, is ended at once as the sweep ends a run no task carries
/// ([`life::end_unfinished`]); a run left in flight any other way (a read
/// or a save that failed) is ended by the sweep, within a minute.
async fn carry_out(inner: Arc<Inner>, run: ActionRunId, busy: Busy) {
    let _busy = busy;
    if AssertUnwindSafe(carry(&inner, run))
        .catch_unwind()
        .await
        .is_err()
    {
        // A panic's text can hold anything the run held: never logged.
        tracing::error!(run_id = %run, "carrying out an action run panicked; it is ended as it was last stored");
        life::end_unfinished(&inner, run, life::LeftBy::ItsTask).await;
    }
}

/// [`carry_out`]'s body. The place is held until it returns or unwinds.
async fn carry(inner: &Inner, id: ActionRunId) {
    let plugin_id = match inner.store.action_run(id).await {
        Ok(Some(record)) => record.run.plugin_id,
        // Approving saved it: it can only have gone with its database.
        Ok(None) => return,
        Err(e) => {
            tracing::error!(run_id = %id, "an approved action run could not be read, so it was not carried out: {e}");
            return;
        }
    };
    let Some(places) = inner.actions.places.get(&plugin_id).cloned() else {
        return;
    };
    // Never closed: the places outlive every run.
    let Ok(_place) = places.acquire_owned().await else {
        return;
    };
    let _running = Placed::raised(&inner.actions);
    let Some((plugin, record)) = start_running(inner, id).await else {
        return;
    };
    Run {
        inner,
        plugin,
        record,
    }
    .carry()
    .await;
}

/// Reads the run again under `transitions`, its place taken, and makes it
/// `running` (saved and announced): `None` when it is to go no further. A
/// run cancelled meanwhile stops as it is; one whose plugin was turned off
/// is `cancelled` with [`NothingDone::TurnedOff`], and one whose plugin can
/// no longer run for another reason with [`NothingDone::Stopped`], each
/// ended by its plan's kind. While the daemon shuts down it
/// is left approved, for the next start to end with its own sentence. A run
/// whose `running` cannot be saved is left approved and holds its record:
/// it can be cancelled, and the sweep ends it, as it ends one whose
/// cancellation here cannot be saved (it keeps its record until then). A
/// command's move to running is flushed to the drive
/// ([`Durability::Flushed`]).
async fn start_running(inner: &Inner, id: ActionRunId) -> Option<(&Managed, RunRecord)> {
    let _one_change = inner.actions.transitions.lock(id).await;
    let mut record = match inner.store.action_run(id).await {
        Ok(Some(record)) => record,
        Ok(None) => return None,
        Err(e) => {
            tracing::error!(run_id = %id, "an approved action run could not be read, so it was not carried out: {e}");
            return None;
        }
    };
    // Cancelled meanwhile, or anything else but approved and waiting.
    if record.run.state != RunState::Proposed || record.run.approved_at.is_none() {
        return None;
    }
    if inner.stopping.load(Ordering::SeqCst) {
        return None;
    }
    let plugin = inner.plugins.get(&record.run.plugin_id);
    let Some(plugin) = plugin.filter(|plugin| inner.usable(plugin)) else {
        // Unusable because the daemon began to stop since it was asked
        // above: left approved, as then.
        if inner.stopping.load(Ordering::SeqCst) {
            return None;
        }
        let turned_off = plugin.is_some_and(|plugin| !plugin.live().enabled);
        let why = if turned_off {
            NothingDone::TurnedOff
        } else {
            NothingDone::Stopped
        };
        let error = why.sentence(record.plan.as_ref());
        end(
            &mut record.run,
            RunState::Cancelled,
            Some(error),
            inner.now(),
        );
        // Should the save fail, the stored run is approved and open: it
        // keeps its record, and the sweep ends it.
        if save_and_announce(inner, &record, Durability::Normal).await {
            inner.actions.release(&record.run);
        }
        return None;
    };
    record.run.state = RunState::Running;
    step(&mut record.run, StepKind::Running, inner.now());
    // A command's move to running is its only mark before it runs: flushed,
    // so that a power loss cannot make a command that ran read `nothing was
    // run`. A plan of requests is flushed before its first request instead
    // ([`Run::note_sending`]), which covers this save too.
    let durability = if matches!(record.plan, Some(PlanToSend::Command { .. })) {
        Durability::Flushed
    } else {
        Durability::Normal
    };
    save_and_announce(inner, &record, durability)
        .await
        .then_some((plugin, record))
}

/// How a save is made durable.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Durability {
    /// The state database's own rule: on the drive by the next checkpoint.
    Normal,
    /// On the drive before the save returns
    /// ([`Store::save_action_run_flushed`]): a save that precedes a send or
    /// a command's start.
    Flushed,
}

/// Saves `record`'s run as `durability` says; a flushed save is logged by
/// the run's id once it is on the drive.
async fn save(inner: &Inner, record: &RunRecord, durability: Durability) -> Result<(), StoreError> {
    match durability {
        Durability::Normal => inner.store.save_action_run(record).await,
        Durability::Flushed => {
            inner.store.save_action_run_flushed(record).await?;
            tracing::debug!(run_id = %record.run.id, "an action run's save was flushed to the drive");
            Ok(())
        }
    }
}

/// Saves `record`'s run and announces it, logging it by its id, plugin,
/// action and state: whether it was saved. `durability` says whether the
/// save is flushed to the drive first. A save that fails is logged by
/// the same and the member over its bound or the store's error, which
/// quotes nothing of the run, and nothing is announced. The caller holds
/// `transitions`.
async fn save_and_announce(inner: &Inner, record: &RunRecord, durability: Durability) -> bool {
    let run = &record.run;
    match save(inner, record, durability).await {
        Ok(()) => {
            tracing::info!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, state = run.state.name(), "an action run changed");
            inner.bus.publish(EventKind::ActionRunUpdated(run.clone()));
            true
        }
        Err(StoreError::OverBound(member)) => {
            tracing::error!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, state = run.state.name(), member, "an action run could not be saved: a member is over its bound");
            false
        }
        Err(e) => {
            tracing::error!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, state = run.state.name(), "an action run could not be saved: {e}");
            false
        }
    }
}

/// A run being carried out, `running` and stored so.
struct Run<'a> {
    inner: &'a Inner,
    plugin: &'a Managed,
    record: RunRecord,
}

impl Run<'_> {
    async fn carry(mut self) {
        let inner = self.inner;
        let plugin = self.plugin;
        let loaded = match &plugin.loaded {
            Ok(loaded) => loaded,
            // Usable means loaded, so never.
            Err(message) => return self.end(RunState::Failed, clean_message(message)).await,
        };
        let Some(decl) = plugin.manifest.action(&self.record.run.action) else {
            let error = ManagerError::UnknownAction.to_string();
            return self.end(RunState::Failed, error).await;
        };
        let target = match self.target().await {
            Ok(target) => target,
            Err(why) => {
                let error = why.sentence(self.record.plan.as_ref());
                return self.end(RunState::Failed, error).await;
            }
        };
        let stored = plugin.live().settings.clone();
        let settings = match settings::effective(&plugin.manifest, &stored) {
            Ok(settings) => settings,
            Err(message) => return self.end(RunState::Failed, clean_message(&message)).await,
        };
        if let Some(approved @ PlanToSend::Command { .. }) = self.record.plan.clone() {
            return self
                .carry_command(decl, target.as_ref(), &settings, approved)
                .await;
        }
        let Some(PlanToSend::Requests { plan: approved }) = self.record.plan.clone() else {
            return self.end(RunState::Failed, NO_PLAN.to_owned()).await;
        };

        // The plan again, with the record as it is now and the settings now.
        let resource = self.record.run.resource.clone();
        let planned = plan::plan_target(
            inner,
            plugin,
            decl,
            resource.as_deref(),
            target.as_ref(),
            &self.record.inputs,
            &settings,
        )
        .await;
        let (send, shown, digest) = match planned {
            Planned::Refused(error) => return self.end(RunState::Refused, error).await,
            Planned::Failed(error) => return self.end(RunState::Failed, error).await,
            Planned::Plan {
                send,
                shown,
                digest,
            } => (send, shown, digest),
        };
        let same = matches!(&send, PlanToSend::Requests { plan } if approved.sends_the_same(plan));
        if !same {
            return self.conflict(send, shown, digest).await;
        }

        // The plugin asked about once more, while nothing has left: turned
        // off or stopped during the second plan, nothing is sent.
        if let Some(why) = off_before_start(inner, plugin) {
            let error = why.sentence(self.record.plan.as_ref());
            return self.end(RunState::Failed, error).await;
        }

        // The approved requests, in order, on the daemon's own send.
        let handle = loaded.services.begin_send();
        let m = approved.requests.len();
        let mut responses: Vec<HttpResponse> = Vec::with_capacity(m);
        let mut refusal = None;
        for (i, request) in approved.requests.iter().enumerate() {
            let n = i + 1;
            if !self.note_sending(n).await {
                return self.end(RunState::Failed, not_saved(n, m)).await;
            }
            match handle.http(request.clone()).await {
                Ok(answer) => match answer.status {
                    200..=299 => responses.push(answer),
                    status @ 300..=399 => {
                        return self.end(RunState::Failed, redirected(n, m, status)).await
                    }
                    status => {
                        refusal = Some((status, n));
                        responses.push(answer);
                        break;
                    }
                },
                Err(e @ (HttpError::Denied { .. } | HttpError::SecretMissing { .. })) => {
                    // Refused before anything left.
                    self.record.run.requests_sent = count(n - 1);
                    return self
                        .end(RunState::Failed, could_not_be_sent(n, m, &e))
                        .await;
                }
                // An answer came, and was more than the daemon reads.
                Err(HttpError::TooLarge) => {
                    return self.end(RunState::Failed, answer_too_large(n)).await
                }
                Err(e @ (HttpError::Timeout | HttpError::Transport { .. })) => {
                    return self.end(RunState::Failed, got_no_answer(n, m, &e)).await
                }
                Err(e) => return self.end(RunState::Failed, got_no_answer(n, m, &e)).await,
            }
        }

        // The plugin reads the answers: what came of the run. Whatever its
        // call ends in but an outcome, the run says that the service was
        // handed requests.
        let completed = match &loaded.backend {
            PluginBackend::Code(rt) => {
                let call = loaded.services.begin_call(CallPurpose::Complete);
                let req = ActionRequest::new(decl.id.clone(), self.record.inputs.clone(), settings)
                    .with_resource(resource)
                    .with_target(target.as_ref().map(plan::item_of));
                rt.complete_action(call, req, approved, responses).await
            }
            PluginBackend::Command | PluginBackend::ManifestOnly => Err(CallError::Contract {
                message: "this plugin has no code for actions".into(),
            }),
        };
        let sent = self.record.run.requests_sent;
        match (completed, refusal) {
            (Ok(outcome), None) => self.done(&outcome).await,
            (Ok(_), Some((status, n))) => {
                self.end(RunState::Failed, service_answered(status, n, m))
                    .await;
            }
            (Err(CallError::Plugin(PluginError::Refused { message })), _) => {
                let error = after_sending(&message, sent, m);
                self.end(RunState::Refused, error).await;
            }
            (Err(CallError::Plugin(PluginError::Conflict { message })), _) => {
                // Final: something was sent.
                let error = after_sending(&message, sent, m);
                self.end(RunState::Conflict, error).await;
            }
            (Err(e), _) => {
                let error = plan::failed_call(inner, plugin, &e);
                let error = after_sending(&error, sent, m);
                self.end(RunState::Failed, error).await;
            }
        }
    }

    /// The record the run is on, read again; none for a run on no record.
    /// Gone or unreadable is why the run fails.
    async fn target(&self) -> Result<Option<ResourceItem>, NothingDone> {
        let run = &self.record.run;
        let (Some(target), Some(resource)) = (&run.target, &run.resource) else {
            return Ok(None);
        };
        match self
            .inner
            .store
            .get_item(&self.plugin.id, resource, &target.id)
            .await
        {
            Ok(Some(item)) => Ok(Some(item)),
            Ok(None) => Err(NothingDone::RecordGone),
            Err(e) => {
                tracing::error!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, "the record of an action run could not be read: {e}");
                Err(NothingDone::RecordUnreadable)
            }
        }
    }

    /// Saves `requests_sent` as `n`, flushed to the drive, before request
    /// `n` is handed over: after a power loss the run reads `up to n of m`
    /// rather than `nothing was sent`. Whether it was saved. When it was
    /// not, the count is put back.
    async fn note_sending(&mut self, n: usize) -> bool {
        let inner = self.inner;
        let _one_change = inner.actions.transitions.lock(self.record.run.id).await;
        self.record.run.requests_sent = count(n);
        let run = &self.record.run;
        match inner.store.save_action_run_flushed(&self.record).await {
            Ok(()) => {
                tracing::debug!(run_id = %run.id, sent = n, "an action run's count of requests sent was flushed to the drive");
                true
            }
            Err(e) => {
                tracing::error!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, "an action run's count of requests sent could not be saved, so the request was not sent: {e}");
                self.record.run.requests_sent = count(n - 1);
                false
            }
        }
    }

    /// The plan asked for again does not send the same: the run holds the
    /// new plan, as it is shown and as it would be sent, with its new
    /// digest, its approval cleared, and awaits a decision on it; its
    /// sentence is ended by the kind of the plan it was approved with, and
    /// says so when the new plan is shown the same as the approved one
    /// ([`NothingDone::PlanChangedUnseen`]): what differs is then sent and
    /// not shown. It keeps its record. The new plan is kept as a start
    /// keeps one ([`within_bounds`]): a member over a bound of what is
    /// stored fails the run with the over-bound sentence, and its record
    /// is given back. A conflict that cannot be saved keeps its record
    /// too: the stored run is `running`, and the sweep ends it.
    async fn conflict(self, send: PlanToSend, shown: RunPlan, digest: String) {
        let inner = self.inner;
        let _one_change = inner.actions.transitions.lock(self.record.run.id).await;
        let mut record = self.record;
        let why = if record.run.plan.as_ref() == Some(&shown) {
            NothingDone::PlanChangedUnseen
        } else {
            NothingDone::PlanChanged
        };
        let error = why.sentence(record.plan.as_ref());
        hold_plan(&mut record, shown, send, digest);
        record.run.approved_by = None;
        record.run.approved_at = None;
        let at = inner.now();
        end(&mut record.run, RunState::Conflict, Some(error), at);
        record.run.awaits_decision = true;
        let record = within_bounds(record, at);
        let saved = save_and_announce(inner, &record, Durability::Normal).await;
        if saved && !record.run.is_open() {
            // Ended, and stored so: nothing holds its record.
            inner.actions.release(&record.run);
        }
    }

    /// Done: the outcome's message and address kept, and a sync asked for
    /// of the run's resource and of each the outcome names that the plugin
    /// declares.
    async fn done(mut self, outcome: &ActionOutcome) {
        let message = clean_message(&outcome.message);
        self.record.run.outcome = Some(RunOutcome {
            message: (!message.is_empty()).then_some(message),
            url: outcome.kept_url(),
        });
        let declared = self.plugin.manifest.resources().len();
        let named: Vec<String> = outcome.sync.iter().take(declared).cloned().collect();
        self.finish(RunState::Done, None, &named).await;
    }

    /// The run of an action bound to a command, its `approved` command
    /// line stored. Unless the action is local, the line is made again from
    /// the record read again (`target`), and a line that differs makes the
    /// run a conflict on the new one, as a plan that changed does: nothing
    /// runs. Then the command is checked and its secrets resolved
    /// ([`command::prepare`]), the plugin is asked about once more, and the
    /// approved line, as it was stored, runs ([`command::run`]). Once the
    /// command started, whatever its ending, a sync of the run's resource
    /// is asked for; never when it did not start.
    async fn carry_command(
        mut self,
        decl: &ActionDecl,
        target: Option<&ResourceItem>,
        settings: &Value,
        approved: PlanToSend,
    ) {
        let inner = self.inner;
        let plugin = self.plugin;
        if decl.effect != Effect::Local {
            let resource = self.record.run.resource.clone();
            let planned = plan::plan_target(
                inner,
                plugin,
                decl,
                resource.as_deref(),
                target,
                &self.record.inputs,
                settings,
            )
            .await;
            match planned {
                Planned::Refused(error) => return self.end(RunState::Refused, error).await,
                Planned::Failed(error) => return self.end(RunState::Failed, error).await,
                Planned::Plan {
                    send,
                    shown,
                    digest,
                } if send != approved => return self.conflict(send, shown, digest).await,
                Planned::Plan { .. } => {}
            }
        }
        let (PlanToSend::Command { program, args, cwd }, Some(binding)) = (approved, &decl.command)
        else {
            let error = ManagerError::UnknownCommand.to_string();
            return self.end(RunState::Failed, error).await;
        };
        let (decl, secrets) = match command::prepare(inner, plugin, &program).await {
            Ok(prepared) => prepared,
            Err(error) => return self.end(RunState::Failed, error).await,
        };
        // Resolving secrets can take a while: turned off or stopped
        // meanwhile, nothing runs.
        if let Some(why) = off_before_start(inner, plugin) {
            let error = why.sentence(self.record.plan.as_ref());
            return self.end(RunState::Failed, error).await;
        }
        // A command that started may have changed what the plugin lists,
        // whatever its ending: a sync of the run's resource is asked for.
        let resource: Vec<String> = self.record.run.resource.iter().cloned().collect();
        match command::run(inner, decl, binding, &args, &cwd, &secrets).await {
            Ended::Done(message) => {
                self.record.run.outcome = Some(RunOutcome { message, url: None });
                self.finish(RunState::Done, None, &resource).await;
            }
            Ended::Refused(error) => {
                self.finish(RunState::Refused, Some(error), &resource).await;
            }
            Ended::Failed {
                error,
                started: true,
            } => self.finish(RunState::Failed, Some(error), &resource).await,
            Ended::Failed {
                error,
                started: false,
            } => self.end(RunState::Failed, error).await,
        }
    }

    /// Ends the run in `state` with `error`.
    async fn end(self, state: RunState, error: String) {
        self.finish(state, Some(error), &[]).await;
    }

    /// Ends the run in `state` with `error`, saves and announces it, and
    /// gives its record back; then asks for a sync of each of `also` the
    /// plugin declares, and, when a request was handed to the service, of
    /// the run's resource. A save that fails is logged, nothing is
    /// announced, and the run keeps its record: the stored run is `running`
    /// and open, so no second run may start beside it. The sweep ends it,
    /// within a minute, once the store answers again
    /// ([`life::end_unfinished`]), and gives its record back then.
    async fn finish(mut self, state: RunState, error: Option<String>, also: &[String]) {
        let inner = self.inner;
        {
            let _one_change = inner.actions.transitions.lock(self.record.run.id).await;
            end(&mut self.record.run, state, error, inner.now());
            if save_and_announce(inner, &self.record, Durability::Normal).await {
                inner.actions.release(&self.record.run);
            }
        }
        let run = &self.record.run;
        let mut kinds: BTreeSet<&str> = also.iter().map(String::as_str).collect();
        if run.requests_sent > 0 {
            kinds.extend(run.resource.as_deref());
        }
        for kind in kinds {
            inner.request_sync(self.plugin, kind);
        }
    }
}

/// `n` as a run counts requests: at most ten.
fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Request `n` of `m` was not sent: the daemon could not save the run
/// before sending it.
fn not_saved(n: usize, m: usize) -> String {
    clean_message(&format!(
        "request {n} of {m} could not be sent: the daemon could not save the run before sending it"
    ))
}

/// Request `n` of `m` was handed over and no answer came, for `reason`.
fn got_no_answer(n: usize, m: usize, reason: &HttpError) -> String {
    clean_message(&format!(
        "request {n} of {m} got no answer ({reason}); it may have reached the service"
    ))
}

/// Request `n` of `m` was answered with a redirect, `status`, which the
/// daemon does not follow. The request reached the service, and a redirect
/// after a write often means the write was done: the sentence says so.
fn redirected(n: usize, m: usize, status: u16) -> String {
    clean_message(&format!(
        "the service answered request {n} of {m} with status {status}, which the daemon does \
         not follow; request {n} was answered with a redirect, so the service may have acted \
         on it"
    ))
}

/// Request `n` was answered, with more than the daemon reads of an answer:
/// the service had the request, and may have acted on it.
fn answer_too_large(n: usize) -> String {
    clean_message(&format!(
        "the service answered request {n}, but its answer was too large to read; it may have \
         acted on the request"
    ))
}

/// Why a run that is `running` goes no further, asked before its first
/// request is handed over or its command runs; `None` when it may go on.
/// The daemon's own stop is read first: a stopping daemon makes every
/// plugin unusable, and the run must not say its plugin was turned off.
fn off_before_start(inner: &Inner, plugin: &Managed) -> Option<NothingDone> {
    if inner.stopping.load(Ordering::SeqCst) {
        return Some(NothingDone::StoppedBeforeStart);
    }
    (!inner.usable(plugin)).then_some(NothingDone::OffBeforeStart)
}

/// Request `n` of `m` was answered `status`, 4xx or 5xx, and the plugin's
/// completion neither refused nor reported a conflict.
fn service_answered(status: u16, n: usize, m: usize) -> String {
    clean_message(&format!(
        "the service answered {status} to request {n} of {m}"
    ))
}

/// `error`, what a completion ended in after `sent` of the plan's `m`
/// requests had been handed to the service, followed by that: `; its
/// request had been handed to the service` for a plan of one request, else
/// `; <sent> of <m> requests had been handed to the service`. The error is
/// cut first, so that the whole is one line within a run's bound with what
/// was sent always kept. Nothing is added when nothing was sent.
fn after_sending(error: &str, sent: u32, m: usize) -> String {
    let error = clean_message(error);
    if sent == 0 {
        return error;
    }
    let said = if m == 1 {
        "; its request had been handed to the service".to_owned()
    } else {
        format!("; {sent} of {m} requests had been handed to the service")
    };
    let room = MAX_MESSAGE_BYTES - said.len();
    let error = if error.len() <= room {
        error
    } else {
        let mut end = room - ELLIPSIS.len_utf8();
        while !error.is_char_boundary(end) {
            end -= 1;
        }
        let mut cut = error[..end].trim_end().to_owned();
        cut.push(ELLIPSIS);
        cut
    };
    clean_message(&format!("{error}{said}"))
}

#[cfg(test)]
mod tests {
    use smithagents_plugin_protocol::text::hidden;

    use super::*;

    /// The longest reason each source gives, with hidden and
    /// direction-changing characters: every sentence is one line of at most
    /// 1 KiB, cut with an ellipsis.
    #[test]
    fn every_sentence_a_run_ends_with_is_one_bounded_line() {
        let long = "no\u{202e} route\u{200b}\n".repeat(80_000);
        let sentences = [
            could_not_be_sent(
                10,
                10,
                &HttpError::Denied {
                    reason: long.clone(),
                },
            ),
            could_not_be_sent(10, 10, &HttpError::SecretMissing { key: long.clone() }),
            got_no_answer(
                10,
                10,
                &HttpError::Transport {
                    message: long.clone(),
                },
            ),
        ];
        for sentence in &sentences {
            assert!(sentence.len() <= MAX_MESSAGE_BYTES, "{}", sentence.len());
            assert!(sentence.ends_with(ELLIPSIS), "{sentence}");
            assert!(!sentence.chars().any(hidden), "{sentence:?}");
        }
        assert!(sentences[2]
            .starts_with("request 10 of 10 got no answer (transport: no route no route"));
        // The short ones, exactly.
        assert_eq!(
            got_no_answer(1, 1, &HttpError::Timeout),
            "request 1 of 1 got no answer (timeout); it may have reached the service"
        );
        assert_eq!(
            answer_too_large(2),
            "the service answered request 2, but its answer was too large to read; it may have \
             acted on the request"
        );
        assert_eq!(
            could_not_be_sent(
                1,
                1,
                &HttpError::SecretMissing {
                    key: "token".into()
                }
            ),
            "request 1 of 1 could not be sent: secret missing: token"
        );
        assert_eq!(
            redirected(2, 2, 307),
            "the service answered request 2 of 2 with status 307, which the daemon does not \
             follow; request 2 was answered with a redirect, so the service may have acted on it"
        );
        assert_eq!(
            service_answered(404, 1, 3),
            "the service answered 404 to request 1 of 3"
        );
        assert_eq!(
            not_saved(1, 2),
            "request 1 of 2 could not be sent: the daemon could not save the run before sending it"
        );
    }

    #[test]
    fn a_completion_that_fails_after_sending_says_what_was_sent() {
        assert_eq!(
            after_sending("the plugin call timed out", 1, 1),
            "the plugin call timed out; its request had been handed to the service"
        );
        assert_eq!(
            after_sending("the fixture refuses", 2, 3),
            "the fixture refuses; 2 of 3 requests had been handed to the service"
        );
        assert_eq!(after_sending("nothing\u{200b}went", 0, 2), "nothing went");
        // The longest a plugin can say: its words are cut, what was sent
        // is kept whole.
        let long = "refused\u{202e} é\u{200b}\n".repeat(80_000);
        for (sent, m, said) in [
            (
                1,
                1,
                "; its request had been handed to the service".to_owned(),
            ),
            (
                10,
                10,
                "; 10 of 10 requests had been handed to the service".to_owned(),
            ),
        ] {
            let error = after_sending(&long, sent, m);
            assert!(error.len() <= MAX_MESSAGE_BYTES, "{}", error.len());
            assert!(error.ends_with(&said), "{error}");
            assert!(error.starts_with("refused é refused é"), "{error}");
            let first = &error[..error.len() - said.len()];
            assert!(first.ends_with(ELLIPSIS), "{first}");
            assert!(!error.chars().any(hidden), "{error:?}");
        }
    }
}
