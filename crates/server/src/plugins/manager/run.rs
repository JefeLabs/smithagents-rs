//! One run of one resource: check the settings, commands and secrets, fetch
//! pages, each checked against the resource's declared fields, until the
//! plugin is done or the page budget is spent, then record the outcome.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::FutureExt;
use serde_json::Value;
use smithagents_core::event::EventKind;
use smithagents_plugin_host::{CallError, CallPurpose, Unresolved};
use smithagents_plugin_protocol::{FieldError, HostMode, PluginError, SyncPage, SyncRequest};
use tokio::time::Instant;

use super::page::{self, CommandFailure};
use super::{
    clean_message, commands, later, wall_after, Inner, Live, Loaded, Managed, PluginBackend,
    Problem,
};
use crate::lifecycle::panic_detail;
use crate::plugins::settings;
use crate::store::StoreError;

const NO_PROGRESS: &str = "the plugin did not advance its cursor";
/// The log's reason for a failed call into a command plugin's runtime,
/// which has no code (the manager runs the command itself).
const CALL_FAILED: &str = "the plugin could not be called";

/// Ends the run's bookkeeping however the run ends: frees the resource slot,
/// counts the run out and wakes the scheduler.
struct RunGuard<'a> {
    inner: &'a Inner,
    plugin: Option<&'a Managed>,
    kind: &'a str,
    token: u64,
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        if let Some(plugin) = self.plugin {
            plugin.end_run(self.kind, self.token);
        }
        self.inner.active.send_modify(|n| *n = n.saturating_sub(1));
        self.inner.wake.notify_one();
    }
}

/// What a run has done so far; kept outside the part that may panic.
struct Progress {
    /// The plugin's generation when the run began.
    generation: u64,
    /// Set when the first call is made.
    started_at: Option<DateTime<Utc>>,
    upserted: u32,
    deleted: u32,
}

/// How a run ended.
enum End {
    /// The plugin said `done`, or the page budget was spent.
    Finished,
    /// The plugin was disabled, given new settings or shut down between pages.
    Interrupted,
    Call(CallError),
    /// A command-bound resource's command gave no page.
    Command(CommandFailure),
    NoProgress,
    /// A page held a value that does not fit its declared field; nothing of
    /// that page was stored.
    Fields(FieldError),
    /// The store refused a page; the message is the host's own.
    Store(String),
    Panicked(String),
}

/// The run of `kind` that the scheduler marked with `token`.
pub(super) async fn run(inner: Arc<Inner>, id: String, kind: String, token: u64) {
    let plugin = inner.plugins.get(&id);
    let _guard = RunGuard {
        inner: &inner,
        plugin,
        kind: &kind,
        token,
    };
    let Some(plugin) = plugin else {
        return;
    };
    let mut progress = Progress {
        generation: plugin.live().generation,
        started_at: None,
        upserted: 0,
        deleted: 0,
    };
    let body = AssertUnwindSafe(body(&inner, plugin, &kind, token, &mut progress));
    if let Err(panic) = body.catch_unwind().await {
        let end = End::Panicked(format!("the sync panicked: {}", panic_detail(&*panic)));
        finish(&inner, plugin, &kind, token, &progress, end).await;
    }
}

async fn body(inner: &Inner, plugin: &Managed, kind: &str, token: u64, progress: &mut Progress) {
    // A slot first: at most `max_concurrent` calls run at once. The
    // semaphore is closed at shutdown.
    let Ok(_permit) = Arc::clone(&inner.permits).acquire_owned().await else {
        return give_up(inner, plugin, kind, token).await;
    };
    let Some(call) = ready(inner, plugin, kind, progress.generation).await else {
        return give_up(inner, plugin, kind, token).await;
    };
    progress.started_at = Some(inner.now());
    inner.publish_status(plugin).await;
    let end = fetch(inner, plugin, kind, &call, progress).await;
    finish(inner, plugin, kind, token, progress, end).await;
}

/// Ends a run that will not call the plugin, and says the resource is not
/// syncing any more: earlier statuses may have said it was.
async fn give_up(inner: &Inner, plugin: &Managed, kind: &str, token: u64) {
    plugin.end_run(kind, token);
    inner.publish_status(plugin).await;
}

/// What a run calls the plugin with.
struct Call<'a> {
    loaded: &'a Loaded,
    settings: Value,
    cursor: Option<String>,
    /// The stored listing state: see [`SyncState`](crate::store::SyncState).
    listing_id: Option<String>,
    listing_from_start: bool,
    generation: u64,
    listing_generation: u64,
}

/// Checks that the run may call the plugin. Settings that do not validate,
/// missing or too old commands and missing secrets stop it before any call (the
/// plugin would only see a missing secret as an HTTP error).
async fn ready<'a>(
    inner: &Inner,
    plugin: &'a Managed,
    kind: &str,
    generation: u64,
) -> Option<Call<'a>> {
    if !plugin.can_run() {
        return None;
    }
    let loaded = plugin.loaded.as_ref().ok()?;
    let (stored, sync, listing_generation) = {
        let live = plugin.live();
        if inner.stopping.load(Ordering::SeqCst) || !live.enabled {
            return None;
        }
        let resource = live.resource(kind)?;
        (
            live.settings.clone(),
            resource.sync.clone(),
            resource.listing_generation,
        )
    };
    // The status already says NeedsSettings.
    let settings = settings::effective(&plugin.manifest, &stored).ok()?;
    let missing_commands = commands::missing_commands(inner, plugin).await;
    if !missing_commands.is_empty() {
        let message = clean_message(&commands::setup_message(&missing_commands));
        tracing::warn!(plugin = %plugin.id, "{message}");
        let mut live = plugin.live();
        if live.generation == generation {
            live.problem = Some(Problem::NeedsSetup {
                commands: missing_commands,
                message,
            });
        }
        return None;
    }
    let missing = missing_secrets(inner, plugin).await;
    if !missing.is_empty() {
        let message = clean_message(&auth_message(&missing));
        // The daemon's secrets service warned of each missing secret already,
        // with what the log may say of it. The message can name what an
        // entry of `secrets.toml` holds (its variable): the keys only here.
        let keys: Vec<&str> = missing.iter().map(|(key, _)| key.as_str()).collect();
        tracing::debug!(
            plugin = %plugin.id,
            missing = %keys.join(", "),
            "the plugin's secrets did not resolve"
        );
        let mut live = plugin.live();
        if live.generation == generation {
            live.problem = Some(Problem::NeedsAuth {
                missing: missing.into_iter().map(|(key, _)| key).collect(),
                message,
            });
        }
        return None;
    }
    Some(Call {
        loaded,
        settings,
        cursor: sync.cursor,
        listing_id: sync.listing_id,
        listing_from_start: sync.listing_from_start,
        generation,
        listing_generation,
    })
}

/// The declared secrets that have no value, in the manifest's order, each
/// with the source's sentence that says why (which names no value).
async fn missing_secrets(inner: &Inner, plugin: &Managed) -> Vec<(String, String)> {
    let mut missing = Vec::new();
    for decl in plugin.manifest.secrets() {
        if let Err(Unresolved(sentence)) =
            inner.secrets.resolve(plugin.manifest.id(), &decl.key).await
        {
            missing.push((decl.key.clone(), sentence));
        }
    }
    missing
}

/// Why the plugin needs auth: `KEY: SENTENCE` for each missing secret,
/// joined by `; `.
fn auth_message(missing: &[(String, String)]) -> String {
    missing
        .iter()
        .map(|(key, sentence)| format!("{key}: {sentence}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Whether the run must stop before its next call. Checked before the first
/// call too: resolving secrets can take a while.
fn interrupted(inner: &Inner, plugin: &Managed, generation: u64) -> bool {
    let live = plugin.live();
    inner.stopping.load(Ordering::SeqCst) || !live.enabled || live.generation != generation
}

/// Calls the plugin page after page. Each call is awaited to its end.
async fn fetch(
    inner: &Inner,
    plugin: &Managed,
    kind: &str,
    call: &Call<'_>,
    progress: &mut Progress,
) -> End {
    let mut cursor = call.cursor.clone();
    // A listing of every item may take several runs, and restarts. Its items
    // carry its id, so its complete snapshot deletes only what none of its
    // pages had. A listing begins with no cursor, or after the last one ended
    // (stored as no id, from the start); with neither known, its start was
    // not seen and its snapshot deletes nothing.
    let (listing_id, whole) = match (&cursor, &call.listing_id) {
        (None, _) => (new_id(), true),
        (Some(_), Some(id)) => (id.clone(), call.listing_from_start),
        (Some(_), None) => (new_id(), call.listing_from_start),
    };
    // The run's kind comes from the manifest, which declares it.
    let decl = plugin.manifest.resource(kind);
    for _ in 0..inner.pages_per_run {
        if interrupted(inner, plugin, call.generation) {
            return End::Interrupted;
        }
        let request = SyncRequest::new(kind, cursor.clone(), call.settings.clone());
        // A resource bound to a command is listed by running it, as the
        // manager runs an action's command; the plugin's runtime has no
        // code to call for it.
        let page = match decl.and_then(|decl| decl.command.as_ref()) {
            Some(binding) => match page::command_page(inner, plugin, binding, &request).await {
                // The command (up to 300 s) may have outlasted the owner's
                // turning the plugin off or changing its settings: the page
                // it printed is not stored. (A call of a loaded plugin ends
                // its page as it was asked for: see the renewal test.)
                Ok(_) if interrupted(inner, plugin, call.generation) => {
                    return End::Interrupted;
                }
                Ok(page) => page,
                Err(failure) => return End::Command(failure),
            },
            None => match &call.loaded.backend {
                PluginBackend::Code(rt) => {
                    let handle = call.loaded.services.begin_call(CallPurpose::Sync);
                    match rt.sync(handle, request).await {
                        Ok(page) => page,
                        Err(e) => return End::Call(e),
                    }
                }
                PluginBackend::Command | PluginBackend::ManifestOnly => {
                    return End::Call(CallError::Contract {
                        message: "this plugin has no code to sync this resource".into(),
                    });
                }
            },
        };
        if !page.done && page.next_cursor == cursor {
            return End::NoProgress;
        }
        // A page with a value that does not fit is not stored at all: not
        // its other items, nor its deletes, nor its cursor, so the next run
        // asks for the same page again.
        if let Some(decl) = decl {
            if let Err(e) = page.upserts.iter().try_for_each(|i| decl.check_item(i)) {
                return End::Fields(e);
            }
        }
        if let Err(e) = store_page(
            inner,
            plugin,
            kind,
            &listing_id,
            whole,
            call.listing_generation,
            &page,
            progress,
        )
        .await
        {
            return match e {
                WriteAbort::Interrupted => End::Interrupted,
                WriteAbort::Store(msg) => End::Store(msg),
            };
        }
        if page.done {
            if page.snapshot_complete && whole {
                match sweep(inner, plugin, kind, &listing_id, call.listing_generation).await {
                    Ok(n) => progress.deleted = progress.deleted.saturating_add(n),
                    Err(SweepAbort::Interrupted) => return End::Interrupted,
                    Err(SweepAbort::Store(e)) => {
                        return End::Store(format!("cannot remove unseen items: {e}"))
                    }
                }
            }
            return End::Finished;
        }
        cursor = page.next_cursor;
    }
    End::Finished
}

enum WriteAbort {
    Interrupted,
    Store(String),
}

enum SweepAbort {
    Interrupted,
    Store(StoreError),
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Stores the page's items, its cursor and the listing state together, and
/// moves the in-memory state along under the same lock, so the two never
/// disagree: the resource's own, and that of each resource whose listing the
/// page's deletes restarted. After a done page the listing is over and the
/// next one starts at the beginning.
#[allow(clippy::too_many_arguments)]
async fn store_page(
    inner: &Inner,
    plugin: &Managed,
    kind: &str,
    listing_id: &str,
    whole: bool,
    listing_generation: u64,
    page: &SyncPage,
    progress: &mut Progress,
) -> Result<(), WriteAbort> {
    let (next_id, next_from_start) = if page.done {
        (None, true)
    } else {
        (Some(listing_id), whole)
    };
    let _writes = plugin.sync_writes.lock().await;
    if plugin
        .live()
        .resource(kind)
        .is_some_and(|r| r.listing_generation != listing_generation)
    {
        return Err(WriteAbort::Interrupted);
    }
    // Read under `sync_writes`: a change of the overrides swaps the manifest
    // under it, so this page is indexed by the declaration the store is
    // rebuilt to.
    let effective = plugin.effective();
    let at = inner.now();
    let applied = inner
        .store
        .apply_page(
            &plugin.id,
            kind,
            listing_id,
            page,
            at,
            next_id,
            next_from_start,
            &effective.manifest,
        )
        .await
        .map_err(|e| WriteAbort::Store(format!("cannot store the page: {e}")))?;
    progress.upserted = progress.upserted.saturating_add(applied.upserted);
    progress.deleted = progress.deleted.saturating_add(applied.deleted);
    let mut live = plugin.live();
    if let Some(r) = live.resource_mut(kind) {
        r.sync.cursor = page.next_cursor.clone();
        r.sync.listing_id = next_id.map(str::to_string);
        r.sync.listing_from_start = next_from_start;
    }
    restart(inner, &mut live, &applied.restarted, at);
    Ok(())
}

/// Removes what the complete listing `listing_id` did not return, and moves
/// the in-memory state of each resource whose listing that restarted under
/// the same lock, as [`store_page`] does. Returns how many of the resource's
/// own items went.
async fn sweep(
    inner: &Inner,
    plugin: &Managed,
    kind: &str,
    listing_id: &str,
    listing_generation: u64,
) -> Result<u32, SweepAbort> {
    let _writes = plugin.sync_writes.lock().await;
    if plugin
        .live()
        .resource(kind)
        .is_some_and(|r| r.listing_generation != listing_generation)
    {
        return Err(SweepAbort::Interrupted);
    }
    let effective = plugin.effective();
    let at = inner.now();
    let applied = inner
        .store
        .delete_unseen(&plugin.id, kind, listing_id, at, &effective.manifest)
        .await
        .map_err(SweepAbort::Store)?;
    restart(inner, &mut plugin.live(), &applied.restarted, at);
    Ok(applied.deleted)
}

/// Moves the in-memory state of each resource the store just restarted as
/// the store moved its row, with the same `at`: its listing starts again
/// from the beginning, and it is due at once. The caller holds the plugin's
/// `sync_writes`, so no save of an older state comes between, and bumping
/// `listing_generation` causes any concurrent in-flight run of the restarted
/// child resource to discard its stale page before writing.
fn restart(inner: &Inner, live: &mut Live, restarted: &[String], at: DateTime<Utc>) {
    if restarted.is_empty() {
        return;
    }
    let now = Instant::now();
    for r in live
        .resources
        .iter_mut()
        .filter(|r| restarted.contains(&r.kind))
    {
        r.sync.cursor = None;
        r.sync.listing_id = None;
        r.sync.listing_from_start = true;
        r.sync.next_due_at = Some(at);
        r.due = now;
        r.listing_generation += 1;
    }
    inner.wake.notify_one();
}

/// When the resource is next due after an ending.
enum Next {
    /// One interval from now.
    Interval,
    /// One interval or the plugin's retry-after, whichever is longer.
    RateLimited(u32),
    /// A failure: count it and back off.
    Backoff,
    /// Leave the due time as it is.
    Unchanged,
}

/// What an ending does to the resource and the plugin.
struct Effect {
    /// The run succeeded: failures and the last error are cleared, and so is
    /// an auth or settings problem.
    ok: bool,
    /// The error shown, already cleaned.
    error: Option<String>,
    next: Next,
    /// A problem that holds or stops the plugin.
    problem: Option<Problem>,
    /// What the daemon's log may say of a failure of a command plugin: one
    /// fixed phrase, never a record's id, a page's text, the command's
    /// output or a panic's text (the sentence above names those, and goes
    /// only into the status). Empty for every other host, whose line
    /// carries the sentence.
    reason: &'static str,
}

/// How errors and logs are redacted for the resource's run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Redaction {
    /// Command-backed resource: log and status show fixed phrases only.
    CommandFixed,
    /// Code-backed resource: standard cleaned error messages.
    Standard,
}

fn redaction_for(plugin: &Managed, kind: &str) -> Redaction {
    let is_command = plugin.manifest.host() == HostMode::Command
        || plugin
            .manifest
            .resource(kind)
            .is_some_and(|decl| decl.command.is_some());
    if is_command {
        Redaction::CommandFixed
    } else {
        Redaction::Standard
    }
}

fn effect(end: End, redaction: Redaction) -> Effect {
    let command = redaction == Redaction::CommandFixed;
    // The fixed phrase for a command plugin, none for the others.
    let reason = |fixed: &'static str| if command { fixed } else { "" };
    // What the status shows: the sentence, or for a command plugin the fixed
    // reason in its place.
    let shown = |sentence: String, fixed: &'static str| {
        if command {
            fixed.to_owned()
        } else {
            sentence
        }
    };
    const FIELDS: &str = "a record does not fit its declared fields";
    const STORE: &str = "the page could not be kept";
    let failed =
        |error: String, next: Next, problem: Option<Problem>, fixed: &'static str| Effect {
            ok: false,
            error: Some(error),
            next,
            problem,
            reason: reason(fixed),
        };
    match end {
        End::Finished => Effect {
            ok: true,
            error: None,
            next: Next::Interval,
            problem: None,
            reason: "",
        },
        End::Interrupted => Effect {
            ok: false,
            error: None,
            next: Next::Unchanged,
            problem: None,
            reason: reason("the run was interrupted"),
        },
        End::NoProgress => failed(
            NO_PROGRESS.into(),
            Next::Backoff,
            None,
            "the page made no progress",
        ),
        // The sentence names an item id and a field key, both the plugin's:
        // a command plugin's status says the fixed reason only.
        End::Fields(e) => failed(
            shown(clean_message(&e.to_string()), FIELDS),
            Next::Backoff,
            None,
            FIELDS,
        ),
        End::Store(message) => failed(
            shown(clean_message(&message), STORE),
            Next::Backoff,
            None,
            STORE,
        ),
        // A panic's text can quote a page: a command plugin's status says
        // only that it panicked.
        End::Panicked(message) => {
            let shown = if command {
                "the sync panicked"
            } else {
                &message
            };
            failed(
                clean_message(shown),
                Next::Backoff,
                None,
                "the sync panicked",
            )
        }
        // Its sentences name nothing the command printed.
        End::Command(failure) => failed(failure.shown, Next::Backoff, None, failure.reason),
        End::Call(e) => {
            let error = clean_message(&e.to_string());
            match e {
                CallError::Plugin(PluginError::Auth { message }) => {
                    let problem = Problem::NeedsAuth {
                        missing: Vec::new(),
                        message: clean_message(&message),
                    };
                    failed(error, Next::Interval, Some(problem), CALL_FAILED)
                }
                CallError::Plugin(PluginError::Settings { message }) => {
                    let problem = Problem::NeedsSettings {
                        message: clean_message(&message),
                    };
                    failed(error, Next::Interval, Some(problem), CALL_FAILED)
                }
                CallError::Plugin(PluginError::RateLimited {
                    retry_after_secs, ..
                }) => failed(
                    error,
                    Next::RateLimited(retry_after_secs),
                    None,
                    CALL_FAILED,
                ),
                CallError::Plugin(PluginError::Http { .. } | PluginError::Other { .. })
                | CallError::Limit { .. }
                | CallError::Contract { .. }
                | CallError::Timeout
                | CallError::Crashed { .. } => failed(error, Next::Backoff, None, CALL_FAILED),
                // An action's errors: a sync that answers with one is
                // retried like `Other`.
                CallError::Plugin(PluginError::Refused { .. } | PluginError::Conflict { .. })
                | CallError::Plugin(_) => failed(error, Next::Backoff, None, CALL_FAILED),
            }
        }
    }
}

/// Records how the run ended, saves the state and publishes the events.
async fn finish(
    inner: &Inner,
    plugin: &Managed,
    kind: &str,
    token: u64,
    progress: &Progress,
    end: End,
) {
    if plugin.loaded.is_err() {
        return;
    }
    let redaction = redaction_for(plugin, kind);
    if matches!(&end, End::Call(CallError::Plugin(PluginError::Auth { .. }))) {
        // The service refused the credentials: after a fresh sign-in the
        // next run must ask the source again, not reuse what it cached.
        inner.secrets.forget(plugin.manifest.id());
    }
    let effect = effect(end, redaction);
    if let Some(error) = &effect.error {
        if redaction == Redaction::CommandFixed {
            // A fixed reason only: the sentence may name a record's id.
            let reason = effect.reason;
            tracing::warn!(plugin = %plugin.id, resource = %kind, reason, "a command plugin's sync failed");
        } else {
            tracing::warn!(plugin = %plugin.id, resource = %kind, "plugin sync failed: {error}");
        }
    }
    let (now, wall) = (Instant::now(), inner.now());
    {
        let mut live = plugin.live();
        // New settings, or enabled again, during the run: what the run met
        // no longer holds the plugin, and the resource is due again now.
        let renewed = live.generation != progress.generation;
        if let Some(r) = live.resource_mut(kind) {
            if progress.started_at.is_some() {
                r.sync.last_run_at = progress.started_at;
            }
            if effect.ok {
                r.sync.last_ok_at = Some(wall);
                r.sync.last_error = None;
                r.sync.failures = 0;
            }
            if let Some(error) = &effect.error {
                r.sync.last_error = Some(error.clone());
            }
            let delay = match effect.next {
                Next::Interval => Some(r.interval),
                Next::RateLimited(secs) => Some(Duration::from_secs(secs.into()).max(r.interval)),
                Next::Backoff => {
                    r.sync.failures = r.sync.failures.saturating_add(1);
                    Some(inner.backoff(r.sync.failures))
                }
                Next::Unchanged => None,
            };
            if let Some(d) = delay {
                r.due = later(now, d);
                r.sync.next_due_at = Some(wall_after(wall, d));
            }
            if renewed {
                r.sync.failures = 0;
                r.due = now;
                r.sync.next_due_at = Some(wall);
            }
            if r.running == Some(token) {
                r.running = None;
            }
        }
        match effect.problem {
            Some(
                held @ (Problem::NeedsAuth { .. }
                | Problem::NeedsSettings { .. }
                | Problem::NeedsSetup { .. }),
            ) => {
                if !renewed {
                    live.problem = Some(held);
                }
            }
            None if effect.ok => live.problem = None,
            None => {}
        }
    }
    inner.persist(plugin, kind).await;
    if progress.upserted > 0 || progress.deleted > 0 {
        inner.bus.publish(EventKind::ResourceSynced {
            plugin_id: plugin.id.clone(),
            resource: kind.to_string(),
            upserted: progress.upserted,
            deleted: progress.deleted,
            at: wall,
        });
    }
    inner.publish_status(plugin).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command plugin's status and log say only that the sync panicked, and
    /// nothing of the panic's text (it can quote a page); another host keeps
    /// the text.
    #[test]
    fn a_panic_of_a_command_plugin_shows_nothing_of_its_text() {
        let text = "the sync panicked: record e1-9f2c says more";
        let command = effect(End::Panicked(text.into()), Redaction::CommandFixed);
        assert_eq!(command.error.as_deref(), Some("the sync panicked"));
        assert_eq!(command.reason, "the sync panicked");
        let wasm = effect(End::Panicked(text.into()), Redaction::Standard);
        assert_eq!(wasm.error.as_deref(), Some(text));
        assert_eq!(wasm.reason, "");
    }

    /// A command plugin's `last_error` names no record, whatever the store
    /// said; another host keeps the store's sentence.
    #[test]
    fn a_store_error_of_a_command_plugin_is_its_fixed_reason() {
        let said = "cannot store the page: item e1-9f2c is bad";
        let command = effect(End::Store(said.into()), Redaction::CommandFixed);
        assert_eq!(command.error.as_deref(), Some("the page could not be kept"));
        assert_eq!(command.reason, "the page could not be kept");
        let wasm = effect(End::Store(said.into()), Redaction::Standard);
        assert_eq!(wasm.error.as_deref(), Some(said));
    }
}
