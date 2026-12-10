//! What the link reads of the daemon's plugins and their tools (with the
//! limits status, the other read at connect the connect does not need), and
//! the commands a tool's view and a record's detail send: a page of a
//! resource's records, a field's values for a filter's menu, a tool's icon
//! file, an intent made from a ticket record, which source repository has a
//! record's branch, the agents and intents a record links to, an agent
//! started from that branch, and the runs of a plugin's actions: a start, an
//! approval, a cancel (each of one run or of a batch), a listing and one run.

use std::future::Future;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_client::{Client, ClientError, PluginItemsParams};
use smithagents_core::action::{ActionBatch, ActionRun, RunApproval, RunFilter, StartRunsRequest};
use smithagents_core::agent::{Agent, RepoMatch};
use smithagents_core::ids::{ActionBatchId, ActionRunId, RepoId};
use smithagents_core::intent::RecordIntentRequest;
use smithagents_core::limits::LimitsStatus;
use smithagents_core::plugin::{ItemsPage, PluginStatus, RecordLinks, ToolInfo, ValuesPage};

use super::{DaemonLink, IntentAnswer, LinkError, LIMITS_READ_TIMEOUT};
use crate::model::Action;

/// Why a read at connect gave nothing: the limits status, the plugins or
/// the tools.
#[derive(Debug, thiserror::Error)]
pub(super) enum ReadFailed {
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("no answer in {0:?}")]
    TimedOut(Duration),
}

impl ReadFailed {
    /// The failure as the app's log gives it: [`super::logged_client_error`]'s
    /// line, or "no answer in" the time limit. Never the daemon's message.
    pub(super) fn logged(&self) -> String {
        match self {
            ReadFailed::Client(error) => super::logged_client_error(error),
            ReadFailed::TimedOut(limit) => format!("no answer in {limit:?}"),
        }
    }
}

/// The commands a tool's view and a record's detail send to the daemon.
/// [`DaemonLink`] is the production implementation; headless tests inject a
/// fake through `ShellOptions::tool_commands`. The reads (the records, a
/// field's values, an icon) tell the model nothing; a command that changes
/// something says how the model learns of it. The futures are `'static`
/// and need not be `Send`, as for [`AgentCommands`](super::AgentCommands).
///
/// The seven calls about the runs of a plugin's actions tell the model
/// nothing either: the caller dispatches
/// [`Action::ActionRunsUpserted`](crate::model::Action::ActionRunsUpserted)
/// with the answer, and the daemon's `action_run_updated` event carries
/// every change after it. A start is not idempotent: sent twice, it makes
/// its runs twice, so a caller whose start got no answer looks at the runs
/// before it sends another.
pub trait ToolCommands {
    /// One page of `resource`'s records, as `params` asks.
    fn plugin_items(
        &self,
        plugin: &str,
        resource: &str,
        params: PluginItemsParams,
    ) -> LocalBoxFuture<'static, Result<ItemsPage, LinkError>>;
    /// The distinct values of `resource`'s `field`, for a filter's menu.
    fn plugin_values(
        &self,
        plugin: &str,
        resource: &str,
        field: &str,
    ) -> LocalBoxFuture<'static, Result<ValuesPage, LinkError>>;
    /// The bytes and version of the icon file the tool shows. The app does
    /// not call it yet: it draws no icon file (decision 14 of
    /// `docs/superpowers/plans/2026-11-29-plugin-tools-in-the-app.md`).
    fn tool_icon(
        &self,
        plugin: &str,
        tool: &str,
    ) -> LocalBoxFuture<'static, Result<(Vec<u8>, String), LinkError>>;
    /// Makes an intent from the ticket record `request` names (the daemon
    /// reads the seed from the record it stores). The link upserts the
    /// answer into the model, as for every intent command
    /// (`DaemonLink::intent_command`); a fake leaves that to the test.
    fn record_intent(&self, request: RecordIntentRequest) -> IntentAnswer;
    /// Which source repository of the Workspace `repository` (a record's
    /// repository identity) is, and whether it has the local branch
    /// `branch`. Reads only.
    fn repo_match(
        &self,
        repository: &str,
        branch: &str,
    ) -> LocalBoxFuture<'static, Result<RepoMatch, LinkError>>;
    /// The open agents and the intents of this daemon the stored record
    /// `item` of `plugin`'s `resource` links to. Reads only.
    fn record_links(
        &self,
        plugin: &str,
        resource: &str,
        item: &str,
    ) -> LocalBoxFuture<'static, Result<RecordLinks, LinkError>>;
    /// Starts an idle agent on a new branch cut from the local branch
    /// `base` of `repo_id`. The model learns of the agent from its
    /// `agent_created` event, as for New agent.
    fn create_agent_from_branch(
        &self,
        repo_id: RepoId,
        base: &str,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>>;
    /// Starts a run of `plugin`'s `action` for each record `request`
    /// names, in the order named, or one run for an action on no record:
    /// all of them or none. Not idempotent.
    fn start_action_runs(
        &self,
        plugin: &str,
        action: &str,
        request: StartRunsRequest,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>>;
    /// Approves run `id`, naming `plan_digest`, the digest of the plan its
    /// approver was shown; the daemon refuses any other.
    fn approve_action_run(
        &self,
        id: ActionRunId,
        plan_digest: &str,
    ) -> LocalBoxFuture<'static, Result<ActionRun, LinkError>>;
    /// Cancels run `id`, which must not have started.
    fn cancel_action_run(
        &self,
        id: ActionRunId,
    ) -> LocalBoxFuture<'static, Result<ActionRun, LinkError>>;
    /// Approves the runs of batch `id` that `runs` names, each with the
    /// digest of the plan its approver was shown, and no other: all of
    /// them or none.
    fn approve_action_batch(
        &self,
        id: ActionBatchId,
        runs: Vec<RunApproval>,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>>;
    /// Cancels each run of batch `id` that has not started.
    fn cancel_action_batch(
        &self,
        id: ActionBatchId,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>>;
    /// One page of the runs `filter` asks for, newest proposal first,
    /// without their inputs. Reads only.
    fn action_runs(
        &self,
        filter: RunFilter,
    ) -> LocalBoxFuture<'static, Result<Vec<ActionRun>, LinkError>>;
    /// Run `id` as it is now. Reads only.
    fn action_run(&self, id: ActionRunId) -> LocalBoxFuture<'static, Result<ActionRun, LinkError>>;
}

impl ToolCommands for DaemonLink {
    fn plugin_items(
        &self,
        plugin: &str,
        resource: &str,
        params: PluginItemsParams,
    ) -> LocalBoxFuture<'static, Result<ItemsPage, LinkError>> {
        let (plugin, resource) = (plugin.to_owned(), resource.to_owned());
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.plugin_items(&plugin, &resource, &params).await?) })
            .boxed_local()
    }

    fn plugin_values(
        &self,
        plugin: &str,
        resource: &str,
        field: &str,
    ) -> LocalBoxFuture<'static, Result<ValuesPage, LinkError>> {
        let (plugin, resource, field) = (plugin.to_owned(), resource.to_owned(), field.to_owned());
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.plugin_values(&plugin, &resource, &field).await?) })
            .boxed_local()
    }

    fn tool_icon(
        &self,
        plugin: &str,
        tool: &str,
    ) -> LocalBoxFuture<'static, Result<(Vec<u8>, String), LinkError>> {
        let (plugin, tool) = (plugin.to_owned(), tool.to_owned());
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.tool_icon(&plugin, &tool).await?) })
            .boxed_local()
    }

    fn record_intent(&self, request: RecordIntentRequest) -> IntentAnswer {
        self.intent_command(move |c| async move { c.create_intent_from_record(&request).await })
            .boxed_local()
    }

    fn repo_match(
        &self,
        repository: &str,
        branch: &str,
    ) -> LocalBoxFuture<'static, Result<RepoMatch, LinkError>> {
        let (repository, branch) = (repository.to_owned(), branch.to_owned());
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.repo_match(&repository, &branch).await?) })
            .boxed_local()
    }

    fn record_links(
        &self,
        plugin: &str,
        resource: &str,
        item: &str,
    ) -> LocalBoxFuture<'static, Result<RecordLinks, LinkError>> {
        let (plugin, resource, item) = (plugin.to_owned(), resource.to_owned(), item.to_owned());
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.record_links(&plugin, &resource, &item).await?) })
            .boxed_local()
    }

    fn create_agent_from_branch(
        &self,
        repo_id: RepoId,
        base: &str,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        let base = base.to_owned();
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.create_agent_from_branch(repo_id, &base).await?) })
            .boxed_local()
    }

    fn start_action_runs(
        &self,
        plugin: &str,
        action: &str,
        request: StartRunsRequest,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>> {
        let (plugin, action) = (plugin.to_owned(), action.to_owned());
        self.cmd
            .clone()
            .run(
                move |c, _| async move { Ok(c.start_action_runs(&plugin, &action, &request).await?) },
            )
            .boxed_local()
    }

    fn approve_action_run(
        &self,
        id: ActionRunId,
        plan_digest: &str,
    ) -> LocalBoxFuture<'static, Result<ActionRun, LinkError>> {
        let plan_digest = plan_digest.to_owned();
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.approve_action_run(id, &plan_digest).await?) })
            .boxed_local()
    }

    fn cancel_action_run(
        &self,
        id: ActionRunId,
    ) -> LocalBoxFuture<'static, Result<ActionRun, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.cancel_action_run(id).await?) })
            .boxed_local()
    }

    fn approve_action_batch(
        &self,
        id: ActionBatchId,
        runs: Vec<RunApproval>,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.approve_action_batch(id, &runs).await?) })
            .boxed_local()
    }

    fn cancel_action_batch(
        &self,
        id: ActionBatchId,
    ) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.cancel_action_batch(id).await?) })
            .boxed_local()
    }

    fn action_runs(
        &self,
        filter: RunFilter,
    ) -> LocalBoxFuture<'static, Result<Vec<ActionRun>, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.action_runs(&filter).await?) })
            .boxed_local()
    }

    fn action_run(&self, id: ActionRunId) -> LocalBoxFuture<'static, Result<ActionRun, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.action_run(id).await?) })
            .boxed_local()
    }
}

/// The reads at connect that the connect does not need, all at once, each
/// given up on after `limit`: the limits status with `limits`, and the
/// plugins and their tools with `plugins` and `tools` (as
/// [`plugins_at_connect`] makes them one action). So together they add at
/// most `limit` to the connect, and none of them can fail it: the daemon may
/// check a plugin's commands to answer (`<command> --version`, up to 10 s),
/// and the connect must not wait for that. The limits status's failure is
/// the caller's to report.
pub(super) async fn optional_reads_at_connect(
    limit: Duration,
    limits: impl Future<Output = Result<LimitsStatus, ClientError>>,
    plugins: impl Future<Output = Result<Vec<PluginStatus>, ClientError>>,
    tools: impl Future<Output = Result<Vec<ToolInfo>, ClientError>>,
) -> (Result<LimitsStatus, ReadFailed>, Action) {
    let (limits, plugins, tools) = tokio::join!(
        within(limit, limits),
        within(limit, plugins),
        within(limit, tools)
    );
    (limits, plugins_at_connect(plugins, tools))
}

/// `read`'s answer, or [`ReadFailed::TimedOut`] once `limit` has passed.
async fn within<T>(
    limit: Duration,
    read: impl Future<Output = Result<T, ClientError>>,
) -> Result<T, ReadFailed> {
    match tokio::time::timeout(limit, read).await {
        Ok(answer) => Ok(answer?),
        Err(_) => Err(ReadFailed::TimedOut(limit)),
    }
}

/// What the plugins and tools read at connect send: `Action::PluginsLoaded`
/// when both were read. The connect does not depend on them: when either
/// read failed or did not answer in time, this is logged once and is
/// `Action::PluginsUnknown`, so the UI drops what it kept from an earlier
/// connection (a daemon that restarted since may have other plugins), and
/// the link connects without them.
pub(super) fn plugins_at_connect(
    plugins: Result<Vec<PluginStatus>, ReadFailed>,
    tools: Result<Vec<ToolInfo>, ReadFailed>,
) -> Action {
    match (plugins, tools) {
        (Ok(plugins), Ok(tools)) => Action::PluginsLoaded { plugins, tools },
        (Err(e), _) | (_, Err(e)) => {
            tracing::warn!(
                "cannot read the plugins or their tools at connect, connecting without them: {}",
                e.logged()
            );
            Action::PluginsUnknown
        }
    }
}

/// What a read after `plugin_updated` events came to: the actions to send, in
/// order, and the plugins whose status did not come (no answer within the
/// limit, or a transport failure; never the daemon's refusal), to be read by
/// the next one.
#[derive(Debug, Default)]
pub(super) struct Reread {
    pub(super) actions: Vec<Action>,
    pub(super) unread: Vec<String>,
}

/// [`reread_reads`] over `client`, each read bounded by
/// [`LIMITS_READ_TIMEOUT`].
pub(super) async fn reread(client: Client, known: bool, named: Vec<String>) -> Reread {
    reread_reads(
        LIMITS_READ_TIMEOUT,
        known,
        named,
        client.tools(),
        async {
            let plugins = client.plugins().await?;
            let tools = client.tools().await?;
            Ok((plugins, tools))
        },
        |id| {
            let client = client.clone();
            async move { client.plugin(&id).await }
        },
    )
    .await
}

/// [`reread`]'s work over any reads, each given up on after `limit` on its own
/// ([`within`]), so a slow one loses nothing of the others. While `known`: the
/// `tools` and `status(id)` for each of `named`, all at once; the actions are
/// `Action::ToolsLoaded` when the tools came, then one
/// `Action::PluginFieldsRead` of the statuses that came. Otherwise
/// `everything` (the plugins and the tools): `Action::PluginsLoaded`, `named`
/// left unread, since the load read them. A read that fails is logged at
/// `debug` (the failure's code, or "no answer in") and sends nothing of its
/// own: what the model holds stays.
pub(super) async fn reread_reads<TF, EF, S, SF>(
    limit: Duration,
    known: bool,
    named: Vec<String>,
    tools: TF,
    everything: EF,
    status: S,
) -> Reread
where
    TF: Future<Output = Result<Vec<ToolInfo>, ClientError>>,
    EF: Future<Output = Result<(Vec<PluginStatus>, Vec<ToolInfo>), ClientError>>,
    S: Fn(String) -> SF,
    SF: Future<Output = Result<PluginStatus, ClientError>>,
{
    if !known {
        return reread_everything(limit, everything).await;
    }
    let statuses =
        futures::future::join_all(named.iter().map(|id| within(limit, status(id.clone()))));
    let (tools, answers) = tokio::join!(within(limit, tools), statuses);
    let mut actions = Vec::new();
    match tools {
        Ok(tools) => actions.push(Action::ToolsLoaded(tools)),
        Err(e) => tracing::debug!("cannot read the tools after a plugin event: {}", e.logged()),
    }
    let (read, unread) = settle_statuses(named, answers);
    if !read.is_empty() {
        actions.push(Action::PluginFieldsRead(read));
    }
    Reread { actions, unread }
}

/// The plugins and the tools read together, as `Action::PluginsLoaded`;
/// nothing when either did not come.
async fn reread_everything(
    limit: Duration,
    everything: impl Future<Output = Result<(Vec<PluginStatus>, Vec<ToolInfo>), ClientError>>,
) -> Reread {
    match within(limit, everything).await {
        Ok((plugins, tools)) => Reread {
            actions: vec![Action::PluginsLoaded { plugins, tools }],
            unread: Vec::new(),
        },
        Err(e) => {
            tracing::debug!(
                "cannot read the plugins after a plugin event: {}",
                e.logged()
            );
            Reread::default()
        }
    }
}

/// Whether `failure` is an answer that did not arrive (no answer in time, no
/// connection, a lost transport): a new read can get it. A refusal, an answer
/// the app cannot decode or take and a request it cannot make would fail again.
fn lost_answer(failure: &ReadFailed) -> bool {
    matches!(
        failure,
        ReadFailed::TimedOut(_)
            | ReadFailed::Client(
                ClientError::Timeout | ClientError::Connect(_) | ClientError::Transport(_)
            )
    )
}

/// The statuses that came, and the plugins of `named` whose status did not
/// arrive (see [`lost_answer`]; any other failure is given up as the daemon's
/// refusal is, and the next event names the plugin again). `answers` are in
/// the order of `named`.
fn settle_statuses(
    named: Vec<String>,
    answers: Vec<Result<PluginStatus, ReadFailed>>,
) -> (Vec<PluginStatus>, Vec<String>) {
    let (mut read, mut unread) = (Vec::new(), Vec::new());
    for (id, answer) in named.into_iter().zip(answers) {
        match answer {
            Ok(status) => read.push(status),
            Err(e) => {
                tracing::debug!(
                    "cannot read a plugin's status after a plugin event: {}",
                    e.logged()
                );
                if lost_answer(&e) {
                    unread.push(id);
                }
            }
        }
    }
    (read, unread)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use tokio::sync::mpsc;

    use super::*;

    /// Log lines written while a test runs.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Captured {
        /// The warnings logged since the last call.
        fn take_warnings(&self) -> Vec<String> {
            let bytes = std::mem::take(&mut *self.0.lock().unwrap());
            String::from_utf8_lossy(&bytes)
                .lines()
                .filter(|line| line.contains("WARN"))
                .map(str::to_owned)
                .collect()
        }
    }

    /// Captures this thread's log until the guard drops. Every test that
    /// reaches the warning listens for it: `tracing` records once, for every
    /// thread, whether anyone wants a log line, and a test reaching it with
    /// no subscriber could record "never" while another listens.
    fn capture() -> (Captured, tracing::subscriber::DefaultGuard) {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(move || writer.clone())
            .finish();
        (captured, tracing::subscriber::set_default(subscriber))
    }

    fn refused() -> ReadFailed {
        ReadFailed::Client(ClientError::Api {
            status: 500,
            code: "internal".into(),
            message: "the store failed".into(),
        })
    }

    fn short(action: &Action) -> String {
        match action {
            Action::PluginsLoaded { plugins, tools } => {
                format!("plugins {}, tools {}", plugins.len(), tools.len())
            }
            Action::PluginsUnknown => "unknown".to_owned(),
            Action::ToolsLoaded(tools) => format!("tools {}", tools.len()),
            Action::PluginFieldsRead(statuses) => {
                let ids: Vec<&str> = statuses.iter().map(|s| s.id.as_str()).collect();
                format!("fields {}", ids.join(","))
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// A plugin's status with this `id`, as the wire gives it.
    fn named_status(id: &str) -> PluginStatus {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": "A plugin", "version": "0.1.0", "host": "command",
            "builtin": false, "enabled": true, "state": {"kind": "ready"},
            "hosts": [], "secrets": [], "settings": [], "resources": []
        }))
        .unwrap()
    }

    #[test]
    fn either_read_failing_at_connect_sends_unknown_with_one_warning() {
        let (log, _guard) = capture();
        let cases = [
            (Err(refused()), Ok(Vec::new()), "unknown"),
            (Ok(Vec::new()), Err(refused()), "unknown"),
            (
                Err(ReadFailed::TimedOut(Duration::from_secs(3))),
                Err(refused()),
                "unknown",
            ),
            (Ok(Vec::new()), Ok(Vec::new()), "plugins 0, tools 0"),
        ];
        for (i, (plugins, tools, expected)) in cases.into_iter().enumerate() {
            let action = plugins_at_connect(plugins, tools);
            assert_eq!(short(&action), expected, "case {i}");
            let warnings = log.take_warnings();
            let wanted = usize::from(expected == "unknown");
            assert_eq!(warnings.len(), wanted, "case {i}: {warnings:?}");
        }
    }

    /// A read that never answers, and counts in `started` the reads begun
    /// when the first of them is given up on (dropped), into `at_first_drop`.
    struct Silent {
        started: Rc<Cell<usize>>,
        at_first_drop: Rc<Cell<Option<usize>>>,
    }

    impl Drop for Silent {
        fn drop(&mut self) {
            if self.at_first_drop.get().is_none() {
                self.at_first_drop.set(Some(self.started.get()));
            }
        }
    }

    fn silent<T>(
        started: &Rc<Cell<usize>>,
        at_first_drop: &Rc<Cell<Option<usize>>>,
    ) -> impl Future<Output = Result<T, ClientError>> {
        let silent = Silent {
            started: started.clone(),
            at_first_drop: at_first_drop.clone(),
        };
        async move {
            let read = silent;
            read.started.set(read.started.get() + 1);
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn the_optional_reads_at_connect_run_at_once_and_none_fails_it() {
        let (log, _guard) = capture();
        let (started, at_first_drop) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(None)));
        let limit = Duration::from_millis(20);
        let reads = optional_reads_at_connect(
            limit,
            silent(&started, &at_first_drop),
            silent(&started, &at_first_drop),
            silent(&started, &at_first_drop),
        );
        let (limits, plugins) = tokio::time::timeout(Duration::from_secs(10), reads)
            .await
            .expect("each read is given up on after its limit");
        // All three had begun when the first was given up on: together they
        // add one limit to the connect, not three.
        assert_eq!(at_first_drop.get(), Some(3), "the reads ran at once");
        // Each is reported as a failure is today: the connect goes on
        // without the status and without the plugins.
        let (tx, mut rx) = mpsc::channel(4);
        assert!(super::super::send_limits_at_connect(&tx, limits)
            .await
            .is_ok());
        assert!(matches!(rx.try_recv(), Ok(Action::LimitsUnknown)));
        assert_eq!(short(&plugins), "unknown");
        let warnings = log.take_warnings();
        assert_eq!(warnings.len(), 2, "one each: {warnings:?}");
        for said in [
            "cannot read the plugins or their tools at connect",
            "cannot read the limits status at connect",
        ] {
            assert!(
                warnings
                    .iter()
                    .any(|w| w.contains(said) && w.contains("no answer in 20ms")),
                "{said}: {warnings:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_read_that_does_not_answer_at_connect_counts_as_failed() {
        let (log, _guard) = capture();
        let limit = Duration::from_millis(20);
        let no_status = || async {
            Err::<LimitsStatus, _>(ClientError::Api {
                status: 500,
                code: "internal".into(),
                message: "the store failed".into(),
            })
        };
        let plugins_hang = async {
            let start = Instant::now();
            let reads =
                optional_reads_at_connect(limit, no_status(), std::future::pending(), async {
                    Ok(Vec::new())
                });
            (reads.await.1, start.elapsed())
        };
        let tools_hang = async {
            let start = Instant::now();
            let reads = optional_reads_at_connect(
                limit,
                no_status(),
                async { Ok(Vec::new()) },
                std::future::pending(),
            );
            (reads.await.1, start.elapsed())
        };
        // Bounded: a read with no limit would wait for ever.
        let both = async { tokio::join!(plugins_hang, tools_hang) };
        let ((first, first_took), (second, second_took)) =
            tokio::time::timeout(Duration::from_secs(10), both)
                .await
                .expect("each read is given up on after its limit");
        assert_eq!(short(&first), "unknown");
        assert!(first_took >= limit, "{first_took:?}");
        assert_eq!(short(&second), "unknown");
        assert!(second_took >= limit, "{second_took:?}");
        let warnings = log.take_warnings();
        assert_eq!(warnings.len(), 2, "one each: {warnings:?}");
        assert!(
            warnings.iter().all(|w| w.contains("no answer in 20ms")),
            "{warnings:?}"
        );
    }

    #[tokio::test]
    async fn a_slow_status_read_loses_neither_the_tools_nor_the_others() {
        let (log, _guard) = capture();
        let limit = Duration::from_millis(20);
        let status = |id: String| async move {
            match id.as_str() {
                "github" => Ok(named_status("github")),
                "gone" => Err(ClientError::Api {
                    status: 404,
                    code: "plugin_not_found".into(),
                    message: "x".into(),
                }),
                _ => std::future::pending().await,
            }
        };
        let read = reread_reads(
            limit,
            true,
            vec!["github".into(), "gone".into(), "notes".into()],
            async { Ok(Vec::new()) },
            std::future::pending(),
            status,
        );
        let answer = tokio::time::timeout(Duration::from_secs(10), read)
            .await
            .expect("each read is bounded");
        let shown: Vec<String> = answer.actions.iter().map(short).collect();
        assert_eq!(shown, ["tools 0", "fields github"]);
        assert_eq!(
            answer.unread,
            ["notes"],
            "the slow one is read next time; the refused one is not"
        );
        assert!(log.take_warnings().is_empty(), "debug lines only");
    }

    #[tokio::test]
    async fn only_a_failure_a_new_read_can_cure_leaves_a_status_unread() {
        let (_log, _guard) = capture();
        let status = |id: String| async move {
            Err::<PluginStatus, _>(match id.as_str() {
                "timeout" => ClientError::Timeout,
                "connect" => ClientError::Connect("x".into()),
                "transport" => ClientError::Transport("x".into()),
                "decode" => ClientError::Decode {
                    path: "/v1/plugins/decode".into(),
                    message: "x".into(),
                },
                "large" => ClientError::ResponseTooLarge { limit_bytes: 1 },
                "segment" => ClientError::InvalidPathSegment,
                _ => ClientError::Api {
                    status: 404,
                    code: "plugin_not_found".into(),
                    message: "x".into(),
                },
            })
        };
        let named = [
            "timeout",
            "connect",
            "transport",
            "decode",
            "large",
            "segment",
            "api",
        ];
        let answer = reread_reads(
            Duration::from_millis(20),
            true,
            named.iter().map(|id| (*id).to_owned()).collect(),
            async { Ok(Vec::new()) },
            std::future::pending(),
            status,
        )
        .await;
        let mut unread = answer.unread;
        unread.sort();
        assert_eq!(
            unread,
            ["connect", "timeout", "transport"],
            "a lost answer is read again; a refusal and what no new read changes are not"
        );
    }

    #[tokio::test]
    async fn a_failed_tools_read_still_brings_the_fields_and_the_other_way_round() {
        let (log, _guard) = capture();
        let limit = Duration::from_millis(20);
        let refused_tools =
            async { Err::<Vec<ToolInfo>, _>(ClientError::Transport("secret detail".into())) };
        let status = |id: String| async move { Ok(named_status(&id)) };
        let answer = reread_reads(
            limit,
            true,
            vec!["github".into()],
            refused_tools,
            std::future::pending(),
            status,
        )
        .await;
        let shown: Vec<String> = answer.actions.iter().map(short).collect();
        assert_eq!(
            shown,
            ["fields github"],
            "no tools action: the model keeps its own"
        );
        assert!(answer.unread.is_empty());

        let no_status = |_: String| async {
            Err::<PluginStatus, _>(ClientError::Transport("secret detail".into()))
        };
        let answer = reread_reads(
            limit,
            true,
            vec!["github".into()],
            async { Ok(Vec::new()) },
            std::future::pending(),
            no_status,
        )
        .await;
        let shown: Vec<String> = answer.actions.iter().map(short).collect();
        assert_eq!(shown, ["tools 0"]);
        assert_eq!(
            answer.unread,
            ["github"],
            "a transport failure is read next time"
        );
        let logged = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
        assert!(
            !logged.contains("secret detail"),
            "the log holds no daemon text"
        );
        assert!(!logged.contains("github"), "the log holds no plugin's id");
    }

    #[tokio::test]
    async fn while_the_plugins_are_unknown_everything_is_read_and_no_name_is_kept() {
        let (_log, _guard) = capture();
        // A status or the tools alone, were they read, would show as actions.
        let status = |id: String| async move { Ok(named_status(&id)) };
        let answer = reread_reads(
            Duration::from_millis(20),
            false,
            vec!["github".into()],
            async { Ok(vec![]) },
            async { Ok((vec![named_status("github")], Vec::new())) },
            status,
        )
        .await;
        let shown: Vec<String> = answer.actions.iter().map(short).collect();
        assert_eq!(shown, ["plugins 1, tools 0"]);
        assert!(answer.unread.is_empty(), "the load read them all");
    }
}
