//! Carrying out an approved run: one of its plugin's four places, the plan
//! asked for again and compared with the approved one, the approved
//! requests sent in order on the daemon's own send, the plugin's
//! completion, and the syncs the run asks for.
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
use smithagents_core::action::{RunOutcome, RunPlan, RunState, StepKind};
use smithagents_core::event::EventKind;
use smithagents_core::ids::ActionRunId;
use smithagents_core::plugin::ResourceItem;
use smithagents_plugin_host::{CallError, CallPurpose};
use smithagents_plugin_protocol::{
    ActionOutcome, ActionRequest, HttpError, HttpResponse, PluginError,
};

use super::plan::{self, Planned};
use super::{end, hold_plan, step, ActionsState};
use crate::plugins::manager::{clean_message, Inner, Managed, ManagerError};
use crate::plugins::settings;
use crate::store::{PlanToSend, RunRecord, StoreError};

/// A conflict found when the plan is asked for again.
const PLAN_CHANGED: &str =
    "the plan changed since it was approved; nothing was sent: approve the new plan or cancel";
/// The record the run is on is gone.
const RECORD_GONE: &str = "the record is no longer stored; nothing was sent";
/// The plugin cannot run any more when the run's place comes.
const TURNED_OFF: &str = "the plugin was turned off before the run started; nothing was sent";
/// The record could not be read, which the daemon needs before it plans
/// again.
const RECORD_UNREADABLE: &str = "the daemon could not read the record; nothing was sent";
/// An approved run that holds no plan of requests: none the daemon makes.
const NO_PLAN: &str = "the daemon holds no plan to send for this run; nothing was sent";

/// Lowers the busy count once, when dropped: [`carry_out`] holds one for
/// the whole of a run's carrying-out, so the count falls once whatever ends
/// it, a panic included.
struct Busy<'a>(&'a ActionsState);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.busy.send_modify(|n| *n = n.saturating_sub(1));
    }
}

/// Carries out the approved run `run`, as the module says. It alone gives
/// back the place the run takes and lowers the busy count its approval
/// raised, each once, whatever ended the run: an ending, a cancel while it
/// waited, a store that failed, or a panic (logged by the run's id only;
/// the run is then left as it was last stored, which a restart ends).
pub(super) async fn carry_out(inner: Arc<Inner>, run: ActionRunId) {
    let _busy = Busy(&inner.actions);
    if AssertUnwindSafe(carry(&inner, run))
        .catch_unwind()
        .await
        .is_err()
    {
        // A panic's text can hold anything the run held: never logged.
        tracing::error!(run_id = %run, "carrying out an action run panicked; it is left as it was last stored");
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
/// run cancelled meanwhile stops as it is; one whose plugin can no longer
/// run is `cancelled`. While the daemon shuts down it is left approved, for
/// the next start to end with its own sentence. A run whose `running`
/// cannot be saved is left approved and holds its record: it can be
/// cancelled.
async fn start_running(inner: &Inner, id: ActionRunId) -> Option<(&Managed, RunRecord)> {
    let _one_change = inner.actions.transitions.lock().await;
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
        end(
            &mut record.run,
            RunState::Cancelled,
            Some(TURNED_OFF.to_owned()),
            inner.now(),
        );
        // Should the save fail, the stored run is approved, which a restart
        // ends; it holds its record no longer either way.
        save_and_announce(inner, &record).await;
        inner.actions.release(&record.run);
        return None;
    };
    record.run.state = RunState::Running;
    step(&mut record.run, StepKind::Running, inner.now());
    save_and_announce(inner, &record)
        .await
        .then_some((plugin, record))
}

/// Saves `record`'s run and announces it, logging it by its id, plugin,
/// action and state: whether it was saved. A save that fails is logged by
/// the same and the member over its bound or the store's error, which
/// quotes nothing of the run, and nothing is announced. The caller holds
/// `transitions`.
async fn save_and_announce(inner: &Inner, record: &RunRecord) -> bool {
    let run = &record.run;
    match inner.store.save_action_run(record).await {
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
            Err(error) => return self.end(RunState::Failed, error.to_owned()).await,
        };
        let stored = plugin.live().settings.clone();
        let settings = match settings::effective(&plugin.manifest, &stored) {
            Ok(settings) => settings,
            Err(message) => return self.end(RunState::Failed, clean_message(&message)).await,
        };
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

        // The approved requests, in order, on the daemon's own send.
        let handle = loaded.services.begin_send();
        let m = approved.requests.len();
        let mut responses: Vec<HttpResponse> = Vec::with_capacity(m);
        let mut refusal = None;
        for (i, request) in approved.requests.iter().enumerate() {
            let n = i + 1;
            if !self.note_sending(n).await {
                return self.end(RunState::Failed, not_recorded(n, m)).await;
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
                Err(
                    e @ (HttpError::Timeout | HttpError::TooLarge | HttpError::Transport { .. }),
                ) => return self.end(RunState::Failed, got_no_answer(n, m, &e)).await,
            }
        }

        // The plugin reads the answers: what came of the run.
        let call = loaded.services.begin_call(CallPurpose::Complete);
        let req = ActionRequest {
            action: decl.id.clone(),
            resource,
            target: target.as_ref().map(plan::item_of),
            inputs: self.record.inputs.clone(),
            settings,
        };
        let completed = loaded
            .runtime
            .complete_action(call, req, approved, responses)
            .await;
        match (completed, refusal) {
            (Ok(outcome), None) => self.done(&outcome).await,
            (Ok(_), Some((status, n))) => {
                self.end(RunState::Failed, service_answered(status, n, m))
                    .await;
            }
            (Err(CallError::Plugin(PluginError::Refused { message })), _) => {
                self.end(RunState::Refused, clean_message(&message)).await;
            }
            (Err(CallError::Plugin(PluginError::Conflict { message })), _) => {
                // Final: something was sent.
                self.end(RunState::Conflict, clean_message(&message)).await;
            }
            (Err(e), _) => {
                let error = plan::failed_call(inner, plugin, loaded.runtime.mode(), &e).await;
                self.end(RunState::Failed, error).await;
            }
        }
    }

    /// The record the run is on, read again; none for a run on no record.
    /// Gone or unreadable is the sentence the run fails with.
    async fn target(&self) -> Result<Option<ResourceItem>, &'static str> {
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
            Ok(None) => Err(RECORD_GONE),
            Err(e) => {
                tracing::error!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, "the record of an action run could not be read: {e}");
                Err(RECORD_UNREADABLE)
            }
        }
    }

    /// Saves `requests_sent` as `n` before request `n` is handed over:
    /// whether it was saved. When it was not, the count is put back.
    async fn note_sending(&mut self, n: usize) -> bool {
        let inner = self.inner;
        let _one_change = inner.actions.transitions.lock().await;
        self.record.run.requests_sent = count(n);
        let run = &self.record.run;
        match inner.store.save_action_run(&self.record).await {
            Ok(()) => true,
            Err(e) => {
                tracing::error!(run_id = %run.id, plugin = %run.plugin_id, action = %run.action, "an action run's count of requests sent could not be saved, so the request was not sent: {e}");
                self.record.run.requests_sent = count(n - 1);
                false
            }
        }
    }

    /// The plan asked for again does not send the same: the run holds the
    /// new plan, as it is shown and as it would be sent, with its new
    /// digest, its approval cleared, and awaits a decision on it. It keeps
    /// its record.
    async fn conflict(mut self, send: PlanToSend, shown: RunPlan, digest: String) {
        let inner = self.inner;
        let _one_change = inner.actions.transitions.lock().await;
        let record = &mut self.record;
        hold_plan(record, shown, send, digest);
        record.run.approved_by = None;
        record.run.approved_at = None;
        end(
            &mut record.run,
            RunState::Conflict,
            Some(PLAN_CHANGED.to_owned()),
            inner.now(),
        );
        record.run.awaits_decision = true;
        if !save_and_announce(inner, record).await {
            // Stored as `running`, which a restart ends: nothing holds it.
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
            url: outcome.web_url().map(str::to_owned),
        });
        let declared = self.plugin.manifest.resources.len();
        let named: Vec<String> = outcome.sync.iter().take(declared).cloned().collect();
        self.finish(RunState::Done, None, &named).await;
    }

    /// Ends the run in `state` with `error`.
    async fn end(self, state: RunState, error: String) {
        self.finish(state, Some(error), &[]).await;
    }

    /// Ends the run in `state` with `error`, saves and announces it, and
    /// gives its record back; then, when a request was handed to the
    /// service, asks for a sync of the run's resource and of each of
    /// `also` the plugin declares. A save that fails is logged, nothing is
    /// announced, and the record is given back all the same: the stored run
    /// is `running`, which a restart ends.
    async fn finish(mut self, state: RunState, error: Option<String>, also: &[String]) {
        let inner = self.inner;
        {
            let _one_change = inner.actions.transitions.lock().await;
            end(&mut self.record.run, state, error, inner.now());
            save_and_announce(inner, &self.record).await;
            inner.actions.release(&self.record.run);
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

/// Request `n` of `m` was refused before anything left, with the host's
/// `reason`.
fn could_not_be_sent(n: usize, m: usize, reason: &HttpError) -> String {
    clean_message(&format!("request {n} of {m} could not be sent: {reason}"))
}

/// Request `n` of `m` was not sent: the daemon could not record that it
/// would be.
fn not_recorded(n: usize, m: usize) -> String {
    clean_message(&format!(
        "request {n} of {m} could not be sent: the daemon could not record it"
    ))
}

/// Request `n` of `m` was handed over and no answer came, for `reason`.
fn got_no_answer(n: usize, m: usize, reason: &HttpError) -> String {
    clean_message(&format!(
        "request {n} of {m} got no answer ({reason}); it may have reached the service"
    ))
}

/// Request `n` of `m` was answered with a redirect, `status`.
fn redirected(n: usize, m: usize, status: u16) -> String {
    clean_message(&format!(
        "the service answered request {n} of {m} with a redirect ({status}), which is not \
         followed; {} before it had been handed to the service",
        n - 1
    ))
}

/// Request `n` of `m` was answered `status`, 4xx or 5xx, and the plugin's
/// completion neither refused nor reported a conflict.
fn service_answered(status: u16, n: usize, m: usize) -> String {
    clean_message(&format!(
        "the service answered {status} to request {n} of {m}"
    ))
}

#[cfg(test)]
mod tests {
    use smithagents_plugin_protocol::text::{hidden, ELLIPSIS};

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
            assert!(sentence.len() <= 1024, "{}", sentence.len());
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
            got_no_answer(2, 3, &HttpError::TooLarge),
            "request 2 of 3 got no answer (response too large); it may have reached the service"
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
            "the service answered request 2 of 2 with a redirect (307), which is not followed; \
             1 before it had been handed to the service"
        );
        assert_eq!(
            service_answered(404, 1, 3),
            "the service answered 404 to request 1 of 3"
        );
        assert_eq!(
            not_recorded(1, 2),
            "request 1 of 2 could not be sent: the daemon could not record it"
        );
    }
}
