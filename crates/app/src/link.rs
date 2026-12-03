//! The app's connection to the daemon: find or start it, take a snapshot,
//! forward its events, reconnect, and run commands.
//!
//! GPUI owns the main thread, so the link runs its own tokio runtime on a
//! dedicated OS thread and talks to the UI through a channel of [`Action`]s.
//! The app is only a client: dropping the link stops its thread but never the
//! daemon, and a healthy daemon is never restarted.
//!
//! A daemon on another machine ([`DaemonPlace::Remote`]) is reached through
//! a [`Connector`]: its relay, on this computer's loopback, carries every
//! connection to the daemon over pinned HTTPS or an SSH port-forward, so
//! the snapshot, the events, the commands and the chat tabs all reach it as
//! they reach a local daemon. A failure that needs the owner stops the link
//! ([`LinkFailure::Stopped`]); the others are tried again.

use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use futures::{FutureExt as _, Stream, StreamExt};
use smithagents_client::remote::{Connector, PathInUse, Remote, RemoteError};
use smithagents_client::{
    ensure_daemon_with, Client, ClientError, EnsureError, FeedbackFile, SpawnOptions,
};
use smithagents_core::agent::{AddSourceControl, Agent, Repo};
use smithagents_core::daemon::{read_lockfile, DaemonToken, DaemonVersion};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::feedback::{
    FeedbackOutcome, FeedbackRequest, FeedbackSettings, FeedbackTargets, SubmissionId,
};
use smithagents_core::ids::{AgentId, IntentId, ItemId, QuestionId, RepoId};
use smithagents_core::intent::{
    AgentDefaults, AnswerInput, CreateIntentRequest, Intent, IntentFilter, Patch, ReviewAction,
};
use smithagents_core::limits::LimitsStatus;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, Notify};
use tokio::time::{Instant, MissedTickBehavior};

use crate::model::{Action, Connection};
use crate::workspace_vm::remote_failure_text;

mod secrets;
mod tools;

pub use secrets::{SecretAnswer, SecretCommands};
pub use tools::ToolCommands;

/// Actions buffered between the link and the UI.
const CHANNEL_CAPACITY: usize = 256;

/// How long a read of the limits status while connected may take before it
/// counts as failed. The events wait while it runs, and the daemon closes a
/// subscriber that falls too far behind, so a read that hangs must not hold
/// them long; the reads after a plugin event and after a secrets event have
/// this limit too. The reads at connect the connect does not need (the
/// limits status, the plugins, the tools, the secrets overview) run at once,
/// each with this limit too.
const LIMITS_READ_TIMEOUT: Duration = Duration::from_secs(3);

/// The most characters of a daemon's error code a log line holds.
const MAX_LOGGED_CODE_CHARS: usize = 64;

/// How long after a connect the limits status is first read again: a daemon
/// that has just started has no CPU figure in its first sample, and has one
/// in the next, 5 seconds later.
const LIMITS_FIRST_READ: Duration = Duration::from_secs(5);

/// How often the limits status is read again after that, while connected.
const LIMITS_READ_EVERY: Duration = Duration::from_secs(15);

/// How long the events stream may bring no frame at all before its
/// connection counts as dropped: the daemon pings each events socket every
/// 20 s (and closes one silent for 45 s itself).
const EVENTS_SILENCE: Duration = Duration::from_secs(45);

/// How long a daemon on another machine may answer that it is still
/// starting before the link stops with "The daemon did not start": each of
/// those answers comes from a start that waited 10 s for its lockfile.
const STILL_STARTING: Duration = Duration::from_secs(60);

/// The longest reconnect delay of a link to a daemon on another machine: a
/// reconnect over a port-forward costs an SSH call.
const REMOTE_BACKOFF_MAX: Duration = Duration::from_secs(30);
/// The delays after a refused key or an unknown host key on the way to a
/// daemon on another machine: see [`LinkConfig::refused_backoff_min`].
const REFUSED_BACKOFF_MIN: Duration = Duration::from_secs(30);
const REFUSED_BACKOFF_MAX: Duration = Duration::from_secs(600);
/// How long a session of a link to a daemon on another machine stays
/// connected before it resets the backoff: see [`LinkConfig::steady`].
const REMOTE_STEADY: Duration = Duration::from_secs(30);

/// Where the daemon is, and how the link connects to it.
#[derive(Debug, Clone)]
pub struct LinkConfig {
    /// Where the daemon runs: on this computer, or on another machine.
    pub daemon: DaemonPlace,
    /// The daemon version this app expects.
    pub version: String,
    /// First reconnect delay; doubles per failed attempt, and per session
    /// shorter than `steady`.
    pub backoff_min: Duration,
    /// Longest reconnect delay.
    pub backoff_max: Duration,
    /// For a daemon on another machine, after a key that was refused or a
    /// host key that is not known ([`RemoteError::permission_failure`],
    /// [`RemoteError::host_key_failure`]): the first delay, which doubles
    /// up to `refused_backoff_max`. 30 s to 10 minutes: such a failure
    /// needs the owner, and asking again often can make that machine ban
    /// this computer. Every other failure keeps `backoff_min` to
    /// `backoff_max`.
    pub refused_backoff_min: Duration,
    pub refused_backoff_max: Duration,
    /// A session connected for less than this does not reset the backoff: the next wait goes
    /// on doubling, as after a failed connect. 30 s for a remote link (`LinkConfig::remote`);
    /// zero for a local one (`LinkConfig::new`), which always resets, as on `main`.
    pub steady: Duration,
    /// How long health, the lists and the subscription may take together
    /// before the daemon counts as unreachable.
    pub snapshot_timeout: Duration,
    /// How long after connecting the limits status is first read again.
    pub limits_first: Duration,
    /// How often the limits status is read again after that while
    /// connected: no event says that the machine's numbers moved, so this is
    /// how old they may be.
    pub limits_interval: Duration,
    /// For a daemon on another machine: how long the events stream may
    /// bring no frame of any kind (an event, or the daemon's ping every
    /// 20 s) before its connection counts as dropped and the link connects
    /// again. A local link's stream has no such limit, as on `main` (a
    /// daemon built before the pings sends none).
    pub events_silence: Duration,
    /// How long a daemon on another machine may answer that it is still
    /// starting before the link stops with "The daemon did not start". Each
    /// of those answers comes after the start waited 10 s; meanwhile the
    /// link asks again after its backoff and shows only its headline.
    pub still_starting: Duration,
}

/// Where the daemon runs: on the runtime the link goes to, this computer or
/// another machine.
#[derive(Clone)]
pub enum DaemonPlace {
    /// On this computer: the daemon of `home`, started from `daemon_bin`
    /// with `spawn`'s extra arguments and environment when none runs there.
    Local {
        home: PathBuf,
        daemon_bin: PathBuf,
        spawn: SpawnOptions,
    },
    /// On another machine, reached through `remote`. `runtime` is the
    /// runtime's name in a sentence as the link starts with it
    /// ([`runtime_in_sentence`](crate::workspace_vm::runtime_in_sentence)),
    /// for the sentences: a name changed later never reaches them.
    Remote {
        remote: Arc<dyn Remote>,
        runtime: String,
    },
}

/// A remote prints as its destination: its configuration also names the
/// `ssh` program and the home there, which no log needs.
impl fmt::Debug for DaemonPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DaemonPlace::Local {
                home,
                daemon_bin,
                spawn,
            } => f
                .debug_struct("Local")
                .field("home", home)
                .field("daemon_bin", daemon_bin)
                .field("spawn", spawn)
                .finish(),
            DaemonPlace::Remote { remote, runtime } => f
                .debug_struct("Remote")
                .field("destination", &remote.config().destination.as_str())
                .field("runtime", runtime)
                .finish(),
        }
    }
}

impl LinkConfig {
    /// A daemon on this computer. Defaults: backoff from 0.5 s to 10 s,
    /// reset by every session that connected, the limits status read again
    /// 5 s after connecting and then every 15 s, no extra daemon arguments.
    pub fn new(home: PathBuf, daemon_bin: PathBuf, version: String) -> Self {
        let daemon = DaemonPlace::Local {
            home,
            daemon_bin,
            spawn: SpawnOptions::default(),
        };
        Self::with_defaults(daemon, version)
    }

    /// A daemon on another machine, reached through `remote`; `runtime` is
    /// the runtime's name in a sentence at the link's start, for the
    /// sentences ([`DaemonPlace::Remote`]). The defaults of
    /// [`LinkConfig::new`], but the backoff goes from 0.5 s to 30 s: a
    /// reconnect costs one SSH call (the check) on a port-forward, and none
    /// over pinned HTTPS while the same daemon answers. Only a session that
    /// stayed connected for 30 s resets it: a daemon that drops each stream
    /// soon after the connect is asked again more slowly each time. An
    /// events stream silent for 45 s counts as dropped, and a daemon still
    /// starting is asked again for up to 60 s.
    pub fn remote(remote: Arc<dyn Remote>, runtime: String, version: String) -> Self {
        let daemon = DaemonPlace::Remote { remote, runtime };
        Self {
            backoff_max: REMOTE_BACKOFF_MAX,
            steady: REMOTE_STEADY,
            ..Self::with_defaults(daemon, version)
        }
    }

    fn with_defaults(daemon: DaemonPlace, version: String) -> Self {
        Self {
            daemon,
            version,
            backoff_min: Duration::from_millis(500),
            backoff_max: Duration::from_secs(10),
            refused_backoff_min: REFUSED_BACKOFF_MIN,
            refused_backoff_max: REFUSED_BACKOFF_MAX,
            steady: Duration::ZERO,
            snapshot_timeout: Duration::from_secs(10),
            limits_first: LIMITS_FIRST_READ,
            limits_interval: LIMITS_READ_EVERY,
            events_silence: EVENTS_SILENCE,
            still_starting: STILL_STARTING,
        }
    }

    /// The home of a daemon on this computer.
    pub fn home(&self) -> Option<&Path> {
        match &self.daemon {
            DaemonPlace::Local { home, .. } => Some(home),
            DaemonPlace::Remote { .. } => None,
        }
    }

    /// The extra arguments and environment of a daemon on this computer
    /// that the link starts.
    pub fn spawn_mut(&mut self) -> Option<&mut SpawnOptions> {
        match &mut self.daemon {
            DaemonPlace::Local { spawn, .. } => Some(spawn),
            DaemonPlace::Remote { .. } => None,
        }
    }
}

/// Why a command did not run or failed.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("not connected to the daemon")]
    NotConnected,
    #[error("the daemon link has stopped")]
    Stopped,
    #[error(transparent)]
    Client(#[from] ClientError),
}

impl LinkError {
    /// The failure as the app's log gives it: "not connected", "the link has
    /// stopped", or [`logged_client_error`]'s line. Never a daemon's message
    /// or a request's address: its `Display` holds both.
    pub fn logged(&self) -> String {
        match self {
            LinkError::NotConnected => "not connected".to_owned(),
            LinkError::Stopped => "the link has stopped".to_owned(),
            LinkError::Client(error) => logged_client_error(error),
        }
    }
}

/// A client's failure as the app's log gives it: "daemon answered STATUS
/// CODE" (the code cleaned, at most 64 characters) for an answer; "the
/// request timed out", "the connection could not be made" or "the request
/// failed" for a transport failure; "the event stream failed"; "a file could
/// not be opened". Never the daemon's message, which can name a variable or
/// a reference, nor the request's address, which can hold a variable's name.
pub(crate) fn logged_client_error(error: &ClientError) -> String {
    match error {
        ClientError::Api { status, code, .. } => format!(
            "daemon answered {status} {}",
            smithagents_core::text::line(code, MAX_LOGGED_CODE_CHARS)
        ),
        ClientError::Http(e) if e.is_timeout() => "the request timed out".to_owned(),
        ClientError::Http(e) if e.is_connect() => "the connection could not be made".to_owned(),
        ClientError::Http(_) => "the request failed".to_owned(),
        ClientError::Ws(_) | ClientError::EventsHandshakeTooLarge => {
            "the event stream failed".to_owned()
        }
        ClientError::File { .. } => "a file could not be opened".to_owned(),
    }
}

/// A failure on the way to another machine as the app's log gives it: one
/// fixed text per variant, never a field (ssh's last line can name a user and
/// a host, an entry's name or a version a machine's own words): its `Display`
/// where that holds no field ("the daemon there cannot be used", …), "ssh
/// failed", "the SSH port-forward failed", "the answer could not be read",
/// "the daemon there is older", "the daemon there is newer".
///
/// Every variant is named, with no catch-all: a variant added later does not
/// compile here until its text is decided.
pub fn logged_remote_error(error: &RemoteError) -> &'static str {
    match error {
        RemoteError::SshMissing => "the ssh program could not be started",
        RemoteError::SshFailed { .. } => "ssh failed",
        RemoteError::SshTimedOut => "ssh did not answer in time",
        RemoteError::NoCheck => "the check could not run on that machine",
        RemoteError::NotInstalled => "the daemon is not installed there",
        RemoteError::Unusable => "the daemon there cannot be used",
        RemoteError::Older { .. } => "the daemon there is older",
        RemoteError::Newer { .. } => "the daemon there is newer",
        RemoteError::DidNotStart { .. } => "the daemon did not start",
        RemoteError::PortInUse { .. } => "the daemon's port is already in use there",
        RemoteError::NotAnswering { .. } => "the daemon is not answering",
        RemoteError::ForwardFailed { .. } => "the SSH port-forward failed",
        RemoteError::BadAnswer(_) => "the answer could not be read",
        RemoteError::CopyFailed { .. } => "the daemon could not be copied there",
        RemoteError::WrongBundle { .. } => "the daemon copied there is not the one this app needs",
        RemoteError::DidNotStop => "the daemon there did not stop",
        RemoteError::NoTar => "tar is not installed there",
        RemoteError::NoBundle { .. } => {
            "there is no daemon on this computer for that kind of machine"
        }
        RemoteError::BadBundle { .. } => "the daemon's bundle on this computer cannot be copied",
        RemoteError::NotWritable => "the daemon's folder there cannot be written",
        RemoteError::NoRoom { .. } => "not enough free space there",
        RemoteError::ForeignBin => {
            "the daemon's folder there has a bin folder that is not SmithAgents' own"
        }
        // Neither the names nor the count: an entry's name is a person's file name.
        RemoteError::StrayInBin { .. } => {
            "the daemon's bin folder there holds entries that are not SmithAgents' own"
        }
        RemoteError::CannotTellMounts => {
            "what is mounted in the daemon's folder there cannot be told"
        }
        RemoteError::RunsWithoutProgram => {
            "a daemon runs there whose program is missing or cannot be used"
        }
        RemoteError::DidNotAnswer => "the daemon there did not answer",
        RemoteError::NoLocalRelay => "the relay on this computer could not be opened",
        RemoteError::RunsThere => "a daemon runs there",
    }
}

/// What kind of failure `last_error` describes, so the UI can react (for
/// example offer a restart on a version mismatch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkErrorKind {
    /// A daemon of another version is running; it was left alone.
    VersionMismatch,
    /// The daemon could not be started.
    StartFailed,
    /// The daemon did not answer, or answered with an error.
    Unreachable,
    Other,
    /// No daemon on the other machine, or one this app cannot use there.
    NotInstalled,
    /// The daemon on the other machine is older than this app's.
    Older,
    /// The daemon on the other machine is newer than this app's.
    Newer,
}

/// The link's last connect error, as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkFailure {
    /// A daemon of another version runs; it was left alone (the app has no
    /// way to stop it yet). `running` is its version, `expected` the one this
    /// app needs. For a daemon of the same version that speaks another wire
    /// protocol, both also name the protocol (see
    /// [`LinkFailure::protocol_mismatch`]).
    VersionMismatch { running: String, expected: String },
    /// Any other failure: its text and kind.
    Other {
        message: String,
        kind: LinkErrorKind,
    },
    /// A failure the link does not retry: it waits until the Workspace is
    /// opened again. Its text is the whole sentence, its first line the
    /// headline.
    Stopped {
        message: String,
        kind: LinkErrorKind,
    },
}

impl LinkFailure {
    /// A daemon of this app's `version` runs, but speaks wire protocol
    /// `running` where this app needs `expected`. To the user it is a daemon
    /// of another version: both are named with their protocol.
    pub fn protocol_mismatch(version: &str, running: u32, expected: u32) -> Self {
        LinkFailure::VersionMismatch {
            running: format!("{version}, protocol {running}"),
            expected: format!("{version}, protocol {expected}"),
        }
    }

    /// The failure as one line of text (also what [`DaemonLink::last_error`]
    /// returns).
    pub fn message(&self) -> String {
        match self {
            LinkFailure::VersionMismatch { running, expected } => {
                format!("smithagentsd {running} is running, but {expected} is expected")
            }
            LinkFailure::Other { message, .. } | LinkFailure::Stopped { message, .. } => {
                message.clone()
            }
        }
    }

    pub fn kind(&self) -> LinkErrorKind {
        match self {
            LinkFailure::VersionMismatch { .. } => LinkErrorKind::VersionMismatch,
            LinkFailure::Other { kind, .. } | LinkFailure::Stopped { kind, .. } => *kind,
        }
    }
}

/// Next reconnect delay: doubled, never above `max`.
fn next_delay(current: Duration, max: Duration) -> Duration {
    current.saturating_mul(2).min(max)
}

/// The backoff bounds made sane: at least 1 ms, `min <= max`.
fn clamp_backoff(min: Duration, max: Duration) -> (Duration, Duration) {
    let max = max.max(Duration::from_millis(1));
    (min.clamp(Duration::from_millis(1), max), max)
}

/// The port and token of the connected daemon: for a daemon on another
/// machine, the relay's port on this computer.
#[derive(Clone, Debug)]
struct Endpoint {
    port: u16,
    token: DaemonToken,
}

/// What commands use while connected.
struct Live {
    client: Client,
    endpoint: Endpoint,
    /// A remote link's: told when a command finds its connection lost, and
    /// the link then connects again, as when its events stream ends. A
    /// local link reports such a failure as the command's alone.
    lost: Option<Arc<Notify>>,
}

#[derive(Default)]
struct Shared {
    /// Set while connected (snapshot taken, events subscribed).
    connected: Mutex<Option<Live>>,
    last_error: Mutex<Option<LinkFailure>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Handle to the link thread. Dropping it stops and joins the thread; the
/// daemon keeps running.
pub struct DaemonLink {
    shared: Arc<Shared>,
    cmd: Commander,
    stop: Arc<Notify>,
    thread: Option<JoinHandle<()>>,
}

impl DaemonLink {
    /// Starts the link thread. The receiver yields what the UI must apply:
    /// `Snapshot`, `IntentsLoaded`, `AgentDefaultsLoaded`, `FeedbackSettingsLoaded`,
    /// `LimitsLoaded` (`LimitsUnknown` when the limits status cannot be read),
    /// `PluginsLoaded` (`PluginsUnknown` when the plugins or their tools
    /// cannot be read), `SecretsLoaded` (`SecretsUnknown` when the secrets
    /// overview cannot be read), `DaemonHostLoaded`, `DataPathChanged`
    /// (`None` for a daemon on this computer), `ConnectionChanged(Connected)`,
    /// then daemon events, each `plugin_updated` followed by `ToolsLoaded`
    /// (`PluginsLoaded` while the plugins are not known) and each
    /// `secrets_updated` by `SecretsLoaded` when that read succeeds, with
    /// `LimitsLoaded` again [`LinkConfig::limits_first`] after
    /// connecting and then every [`LinkConfig::limits_interval`] (each
    /// followed by a read of the overview while the connect's read has not
    /// been answered by one since); after a
    /// loss `ConnectionChanged(Reconnecting)` and the same loads again. After
    /// a failure it does not retry ([`LinkFailure::Stopped`]) the link sends
    /// `ConnectionChanged(Reconnecting)` and waits until it is dropped.
    ///
    /// Nothing here waits for the network: the connector of a daemon on
    /// another machine is made on the link's thread. Dropping the link stops
    /// that thread at once, and nothing on its way out waits for the network
    /// or for a process: the relay closes, a port-forward's `ssh` and an
    /// `ssh` call under way are killed with their process groups, and the
    /// forward's folder is removed.
    pub fn start(config: LinkConfig) -> (DaemonLink, mpsc::Receiver<Action>) {
        let (tx, rx) = mpsc::channel(CHANNEL_CAPACITY);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime builds");
        let handle = runtime.handle().clone();
        let shared = Arc::new(Shared::default());
        let stop = Arc::new(Notify::new());
        let thread = {
            let (shared, stop, tx) = (shared.clone(), stop.clone(), tx.clone());
            std::thread::Builder::new()
                .name("smithagents-link".into())
                .spawn(move || {
                    runtime.block_on(async {
                        tokio::select! {
                            () = stop.notified() => {}
                            // Nobody listens any more: stop retrying.
                            () = tx.closed() => {}
                            () = run(config, shared, tx.clone()) => {}
                        }
                    });
                    // Shutting the runtime down cancels command tasks still
                    // running. It does not wait for a blocking task (a host
                    // name being looked up for a remote daemon's HTTPS), so
                    // whoever joins this thread never waits on the network.
                    runtime.shutdown_background();
                })
                .expect("link thread spawns")
        };
        let link = DaemonLink {
            cmd: Commander {
                shared: shared.clone(),
                handle,
                tx,
            },
            shared,
            stop,
            thread: Some(thread),
        };
        (link, rx)
    }

    /// Stops the link thread and waits for it. The daemon is left running.
    pub fn shutdown(mut self) {
        self.stop_and_join();
    }

    fn stop_and_join(&mut self) {
        // `notify_one` stores a permit, so this works even before the loop polls.
        self.stop.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// The latest connect error, cleared once connected again.
    pub fn last_failure(&self) -> Option<LinkFailure> {
        lock(&self.shared.last_error).clone()
    }

    /// The text of [`DaemonLink::last_failure`].
    pub fn last_error(&self) -> Option<String> {
        lock(&self.shared.last_error)
            .as_ref()
            .map(LinkFailure::message)
    }

    /// The kind of [`DaemonLink::last_failure`].
    pub fn last_error_kind(&self) -> Option<LinkErrorKind> {
        lock(&self.shared.last_error)
            .as_ref()
            .map(LinkFailure::kind)
    }

    /// Whether the link thread has ended (shut down, or nobody listens).
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    /// Port and token of the connected daemon, for the web tabs: for a
    /// daemon on another machine, the relay's port on this computer.
    pub fn connection_info(&self) -> Option<(u16, DaemonToken)> {
        lock(&self.shared.connected)
            .as_ref()
            .map(|live| (live.endpoint.port, live.endpoint.token.clone()))
    }

    /// The commands return `'static` futures, so a UI executor can hold them
    /// without borrowing the link.
    pub fn create_agent(
        &self,
        repo_id: RepoId,
    ) -> impl Future<Output = Result<Agent, LinkError>> + Send + 'static {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.create_agent(repo_id).await?) })
    }

    /// Adds the repo, with the source control `choice` says, and tells the
    /// UI with `Action::RepoAdded` (repos have no event). The action is sent
    /// from the link's runtime, so it is not lost when the caller drops the
    /// future.
    pub fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> impl Future<Output = Result<Repo, LinkError>> + Send + 'static {
        let path = path.to_owned();
        self.cmd.clone().run(move |c, tx| async move {
            let repo = c.add_repo(&path, choice).await?;
            let _ = tx.send(Action::RepoAdded(repo.clone())).await;
            Ok(repo)
        })
    }

    /// Turns repository `id`'s source control on (git) or off, and tells the
    /// UI with `Action::RepoUpdated`, sent from the link's runtime like
    /// [`DaemonLink::add_repo`]'s. Then it reads the feedback settings again
    /// and sends them as `Action::FeedbackSettingsLoaded`: turning it off for
    /// the meta repository clears that choice, and neither the answer nor an
    /// event says so. The switch stands when that read fails.
    pub fn set_source_control(
        &self,
        id: RepoId,
        on: bool,
    ) -> impl Future<Output = Result<Repo, LinkError>> + Send + 'static {
        self.cmd.clone().run(move |c, tx| async move {
            let repo = c.set_source_control(id, on).await?;
            let _ = tx.send(Action::RepoUpdated(repo.clone())).await;
            match c.feedback_settings().await {
                Ok(settings) => {
                    let _ = tx.send(Action::FeedbackSettingsLoaded(settings)).await;
                }
                Err(e) => tracing::warn!(
                    repo = %id,
                    error = %logged_client_error(&e),
                    "cannot read the feedback settings after a source control switch"
                ),
            }
            Ok(repo)
        })
    }

    pub fn close_agent(
        &self,
        id: AgentId,
    ) -> impl Future<Output = Result<(), LinkError>> + Send + 'static {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.close_agent(id).await?) })
    }

    pub fn create_intent(
        &self,
        req: CreateIntentRequest,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        self.intent_command(move |c| async move { c.create_intent(req).await })
    }

    pub fn update_intent(
        &self,
        id: IntentId,
        patch: Patch,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        self.intent_command(move |c| async move { c.update_intent(id, patch).await })
    }

    pub fn answer_question(
        &self,
        id: IntentId,
        question: QuestionId,
        answer: AnswerInput,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        self.intent_command(move |c| async move { c.answer_question(id, question, answer).await })
    }

    pub fn retry_polish(
        &self,
        id: IntentId,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        self.intent_command(move |c| async move { c.retry_polish(id).await })
    }

    /// Accepts, edits (which also accepts) or drops one item.
    pub fn review_item(
        &self,
        id: IntentId,
        item: ItemId,
        action: ReviewAction,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        self.intent_command(move |c| async move {
            match action {
                ReviewAction::Accept => c.accept_item(id, item).await,
                ReviewAction::Edit(text) => c.edit_item(id, item, &text).await,
                ReviewAction::Drop => c.drop_item(id, item).await,
            }
        })
    }

    pub fn send_intent(
        &self,
        id: IntentId,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        self.intent_command(move |c| async move { c.send_intent(id).await })
    }

    pub fn resolve_intent(
        &self,
        id: IntentId,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        self.intent_command(move |c| async move { c.resolve_intent(id).await })
    }

    /// Stores the defaults and tells the UI with `Action::AgentDefaultsLoaded`
    /// (settings have no event), sent from the link's runtime like
    /// [`DaemonLink::add_repo`]'s.
    pub fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> impl Future<Output = Result<AgentDefaults, LinkError>> + Send + 'static {
        self.cmd.clone().run(move |c, tx| async move {
            let stored = c.set_agent_defaults(defaults).await?;
            let _ = tx.send(Action::AgentDefaultsLoaded(stored.clone())).await;
            Ok(stored)
        })
    }

    /// Stores the feedback settings and tells the UI with
    /// `Action::FeedbackSettingsLoaded`, like [`DaemonLink::set_agent_defaults`].
    pub fn set_feedback_settings(
        &self,
        settings: FeedbackSettings,
    ) -> impl Future<Output = Result<FeedbackSettings, LinkError>> + Send + 'static {
        self.cmd.clone().run(move |c, tx| async move {
            let stored = c.set_feedback_settings(&settings).await?;
            let _ = tx
                .send(Action::FeedbackSettingsLoaded(stored.clone()))
                .await;
            Ok(stored)
        })
    }

    /// The repositories Submit can choose from and the commands' readiness.
    pub fn feedback_targets(
        &self,
    ) -> impl Future<Output = Result<FeedbackTargets, LinkError>> + Send + 'static {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.feedback_targets().await?) })
    }

    /// Sends a submission; an intent it created reaches the UI as
    /// `Action::IntentUpserted` before the answer does, from the link's
    /// runtime like [`DaemonLink::add_repo`]'s.
    pub fn submit_feedback(
        &self,
        request: FeedbackRequest,
        files: Vec<FeedbackFile>,
    ) -> impl Future<Output = Result<FeedbackOutcome, LinkError>> + Send + 'static {
        self.feedback_command(move |c| async move { c.submit_feedback(&request, &files).await })
    }

    /// Runs the steps of a recorded submission that did not succeed; answered
    /// as [`DaemonLink::submit_feedback`] is.
    pub fn retry_feedback(
        &self,
        id: SubmissionId,
    ) -> impl Future<Output = Result<FeedbackOutcome, LinkError>> + Send + 'static {
        self.feedback_command(move |c| async move { c.retry_feedback(id).await })
    }

    /// An idea intent's "Open pull request" (`public_acknowledged`: the user
    /// confirmed that a public repository shows the screenshots to anyone);
    /// the answer reaches the UI as `Action::IntentUpserted` too, as for
    /// every intent command.
    pub fn open_pull_request(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        self.intent_command(
            move |c| async move { c.open_pull_request(id, public_acknowledged).await },
        )
    }

    /// An idea intent's "Create implementation intent" (`public_acknowledged`
    /// as for [`Self::open_pull_request`]); the new intent reaches the UI as
    /// `Action::IntentUpserted` too.
    pub fn create_implementation_intent(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        self.intent_command(move |c| async move {
            c.create_implementation_intent(id, public_acknowledged)
                .await
        })
    }

    /// Runs one submission or retry; an intent in its outcome reaches the UI
    /// as `Action::IntentUpserted` first.
    fn feedback_command<F, Fut>(
        &self,
        command: F,
    ) -> impl Future<Output = Result<FeedbackOutcome, LinkError>> + Send + 'static
    where
        F: FnOnce(Client) -> Fut + Send + 'static,
        Fut: Future<Output = Result<FeedbackOutcome, ClientError>> + Send + 'static,
    {
        self.cmd.clone().run(move |c, tx| async move {
            let outcome = command(c).await?;
            if let Some(intent) = &outcome.intent {
                let _ = tx.send(Action::IntentUpserted(intent.clone())).await;
            }
            Ok(outcome)
        })
    }

    /// Runs one intent command and hands its answer to the UI as
    /// `Action::IntentUpserted` too, from the link's runtime, so the model
    /// has it even when the caller drops the future (the event of the same
    /// change may come before or after it; the model keeps the later copy).
    fn intent_command<F, Fut>(
        &self,
        command: F,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static
    where
        F: FnOnce(Client) -> Fut + Send + 'static,
        Fut: Future<Output = Result<Intent, ClientError>> + Send + 'static,
    {
        self.cmd.clone().run(move |c, tx| async move {
            let intent = command(c).await?;
            let _ = tx.send(Action::IntentUpserted(intent.clone())).await;
            Ok(intent)
        })
    }
}

/// The commands the shell's views send to the daemon: the agents pane's
/// create and close, and the Settings pane's add repository and source
/// control switch. [`DaemonLink`] is the production implementation; headless
/// tests inject a fake through `ShellOptions::commands` so they need no
/// daemon.
///
/// The futures are `'static` (a UI executor holds them without borrowing the
/// implementation) and need not be `Send`: the shell awaits them on GPUI's
/// foreground executor.
pub trait AgentCommands {
    fn create_agent(&self, repo_id: RepoId) -> LocalBoxFuture<'static, Result<Agent, LinkError>>;
    fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>>;
    /// Adds the local folder at `path`, with the source control `choice`
    /// says. The model learns of it through `Action::RepoAdded`, which the
    /// link sends itself (a fake leaves that to the test).
    fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>>;
    /// Turns repository `id`'s source control on (git) or off. The model
    /// learns of the answer through `Action::RepoUpdated`, and of the
    /// feedback settings through `Action::FeedbackSettingsLoaded`, which the
    /// link sends itself (a fake leaves that to the test).
    fn set_source_control(
        &self,
        id: RepoId,
        on: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>>;
}

impl AgentCommands for DaemonLink {
    fn create_agent(&self, repo_id: RepoId) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        DaemonLink::create_agent(self, repo_id).boxed_local()
    }

    fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        DaemonLink::close_agent(self, id).boxed_local()
    }

    fn add_repo(
        &self,
        path: &Path,
        choice: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        DaemonLink::add_repo(self, path, choice).boxed_local()
    }

    fn set_source_control(
        &self,
        id: RepoId,
        on: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        DaemonLink::set_source_control(self, id, on).boxed_local()
    }
}

/// The daemon's answer to an intent command: the intent as it now is.
pub type IntentAnswer = LocalBoxFuture<'static, Result<Intent, LinkError>>;

/// The commands the Intents pane and Settings → Agent defaults send to the
/// daemon. [`DaemonLink`] is the production implementation; headless tests
/// inject a fake through `ShellOptions::intent_commands`.
///
/// The model learns of each answer through `Action::IntentUpserted` (or
/// `Action::AgentDefaultsLoaded`), which the link sends itself; a fake leaves
/// that to the test. The futures are `'static` and need not be `Send`, as for
/// [`AgentCommands`].
pub trait IntentCommands {
    fn create_intent(&self, req: CreateIntentRequest) -> IntentAnswer;
    fn update_intent(&self, id: IntentId, patch: Patch) -> IntentAnswer;
    fn answer_question(
        &self,
        id: IntentId,
        question: QuestionId,
        answer: AnswerInput,
    ) -> IntentAnswer;
    fn retry_polish(&self, id: IntentId) -> IntentAnswer;
    /// Accepts, edits (which also accepts) or drops one item.
    fn review_item(&self, id: IntentId, item: ItemId, action: ReviewAction) -> IntentAnswer;
    fn send_intent(&self, id: IntentId) -> IntentAnswer;
    fn resolve_intent(&self, id: IntentId) -> IntentAnswer;
    fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> LocalBoxFuture<'static, Result<AgentDefaults, LinkError>>;
}

impl IntentCommands for DaemonLink {
    fn create_intent(&self, req: CreateIntentRequest) -> IntentAnswer {
        DaemonLink::create_intent(self, req).boxed_local()
    }

    fn update_intent(&self, id: IntentId, patch: Patch) -> IntentAnswer {
        DaemonLink::update_intent(self, id, patch).boxed_local()
    }

    fn answer_question(
        &self,
        id: IntentId,
        question: QuestionId,
        answer: AnswerInput,
    ) -> IntentAnswer {
        DaemonLink::answer_question(self, id, question, answer).boxed_local()
    }

    fn retry_polish(&self, id: IntentId) -> IntentAnswer {
        DaemonLink::retry_polish(self, id).boxed_local()
    }

    fn review_item(&self, id: IntentId, item: ItemId, action: ReviewAction) -> IntentAnswer {
        DaemonLink::review_item(self, id, item, action).boxed_local()
    }

    fn send_intent(&self, id: IntentId) -> IntentAnswer {
        DaemonLink::send_intent(self, id).boxed_local()
    }

    fn resolve_intent(&self, id: IntentId) -> IntentAnswer {
        DaemonLink::resolve_intent(self, id).boxed_local()
    }

    fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> LocalBoxFuture<'static, Result<AgentDefaults, LinkError>> {
        DaemonLink::set_agent_defaults(self, defaults).boxed_local()
    }
}

/// The commands the Feedback tool, Settings → Source repositories and an idea
/// intent's detail send to the daemon. [`DaemonLink`] is the production
/// implementation; headless tests inject a fake through
/// `ShellOptions::feedback_commands`. As for [`IntentCommands`], the link
/// tells the model of each answer itself: the settings, the intent an
/// outcome carries (`Action::IntentUpserted`, before the outcome is
/// answered), and the intent an idea action answers with.
pub trait FeedbackCommands {
    fn set_feedback_settings(
        &self,
        settings: FeedbackSettings,
    ) -> LocalBoxFuture<'static, Result<FeedbackSettings, LinkError>>;
    fn feedback_targets(&self) -> LocalBoxFuture<'static, Result<FeedbackTargets, LinkError>>;
    /// Sends `request` and uploads `files` (each local file as its part).
    fn submit_feedback(
        &self,
        request: FeedbackRequest,
        files: Vec<FeedbackFile>,
    ) -> LocalBoxFuture<'static, Result<FeedbackOutcome, LinkError>>;
    fn retry_feedback(
        &self,
        id: SubmissionId,
    ) -> LocalBoxFuture<'static, Result<FeedbackOutcome, LinkError>>;
    /// Pushes the idea intent's work as its idea branch and opens a draft
    /// pull request; `public_acknowledged` once the user confirmed that a
    /// public repository shows the screenshots to anyone. The link upserts
    /// the answer.
    fn open_pull_request(&self, id: IntentId, public_acknowledged: bool) -> IntentAnswer;
    /// Creates the idea intent's implementation intent (once);
    /// `public_acknowledged` once the user confirmed that its agent's pull
    /// request may show the idea's files to anyone. The link upserts the
    /// answer.
    fn create_implementation_intent(&self, id: IntentId, public_acknowledged: bool)
        -> IntentAnswer;
}

impl FeedbackCommands for DaemonLink {
    fn set_feedback_settings(
        &self,
        settings: FeedbackSettings,
    ) -> LocalBoxFuture<'static, Result<FeedbackSettings, LinkError>> {
        DaemonLink::set_feedback_settings(self, settings).boxed_local()
    }

    fn feedback_targets(&self) -> LocalBoxFuture<'static, Result<FeedbackTargets, LinkError>> {
        DaemonLink::feedback_targets(self).boxed_local()
    }

    fn submit_feedback(
        &self,
        request: FeedbackRequest,
        files: Vec<FeedbackFile>,
    ) -> LocalBoxFuture<'static, Result<FeedbackOutcome, LinkError>> {
        DaemonLink::submit_feedback(self, request, files).boxed_local()
    }

    fn retry_feedback(
        &self,
        id: SubmissionId,
    ) -> LocalBoxFuture<'static, Result<FeedbackOutcome, LinkError>> {
        DaemonLink::retry_feedback(self, id).boxed_local()
    }

    fn open_pull_request(&self, id: IntentId, public_acknowledged: bool) -> IntentAnswer {
        DaemonLink::open_pull_request(self, id, public_acknowledged).boxed_local()
    }

    fn create_implementation_intent(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> IntentAnswer {
        DaemonLink::create_implementation_intent(self, id, public_acknowledged).boxed_local()
    }
}

/// What commands need, cloneable into `'static` futures.
#[derive(Clone)]
struct Commander {
    shared: Arc<Shared>,
    handle: Handle,
    tx: mpsc::Sender<Action>,
}

impl Commander {
    /// Runs `f` on the link's runtime, so it works from any executor. On a
    /// remote link, a failure that says its connection was lost makes the
    /// link connect again: through a relay, the events socket can go on
    /// while new connections fail (a daemon's HTTPS listener that is full).
    async fn run<T, F, Fut>(self, f: F) -> Result<T, LinkError>
    where
        T: Send + 'static,
        F: FnOnce(Client, mpsc::Sender<Action>) -> Fut,
        Fut: Future<Output = Result<T, LinkError>> + Send + 'static,
    {
        let (client, lost) = lock(&self.shared.connected)
            .as_ref()
            .map(|live| (live.client.clone(), live.lost.clone()))
            .ok_or(LinkError::NotConnected)?;
        let command = f(client, self.tx);
        let task = self.handle.spawn(async move {
            let answer = command.await;
            if let Err(LinkError::Client(e)) = &answer {
                tell_if_lost(e, lost.as_deref());
            }
            answer
        });
        task.await.map_err(|_| LinkError::Stopped)?
    }
}

/// Whether a request's failure says its connection was lost: it could not
/// be made, or it ended before the whole answer came. A time limit that
/// passed is not that.
fn connection_lost(error: &ClientError) -> bool {
    matches!(error, ClientError::Http(e)
        if !e.is_timeout() && (e.is_connect() || e.is_request() || e.is_body()))
}

/// Tells `lost` (a remote link's; a local link has none) when `error` says
/// its connection was lost.
fn tell_if_lost(error: &ClientError, lost: Option<&Notify>) {
    if let Some(lost) = lost.filter(|_| connection_lost(error)) {
        lost.notify_one();
    }
}

impl Drop for DaemonLink {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

/// Why a session ended.
enum Exit {
    /// The UI dropped its receiver: nothing left to serve.
    ReceiverGone,
    /// The stream ended after being connected, or a remote link's request
    /// found its connection lost.
    StreamEnded,
    Failed(LinkFailure),
    /// A key refused, or a host key not known, on the way to a daemon on
    /// another machine: retried as `Failed`, after the slower backoff of
    /// [`LinkConfig::refused_backoff_min`].
    Refused(LinkFailure),
}

fn unreachable(e: impl std::fmt::Display) -> Exit {
    Exit::Failed(LinkFailure::Other {
        message: format!("could not reach the daemon: {e}"),
        kind: LinkErrorKind::Unreachable,
    })
}

async fn run(config: LinkConfig, shared: Arc<Shared>, tx: mpsc::Sender<Action>) {
    let (backoff_min, backoff_max) = clamp_backoff(config.backoff_min, config.backoff_max);
    let mut delay = backoff_min;
    let (refused_min, refused_max) =
        clamp_backoff(config.refused_backoff_min, config.refused_backoff_max);
    let mut refused_delay = refused_min;
    let mut announced = false;
    let mut source = match Source::open(&config).await {
        Ok(source) => source,
        Err(failure) => return stopped(failure, &shared, &tx, announced).await,
    };
    loop {
        let mut connected_at = None;
        let exit = session(&config, &mut source, &shared, &tx, &mut connected_at).await;
        // At once, before any wait: until the next connect has finished, the
        // relay carries nothing to a port-forward.
        source.pause();
        *lock(&shared.connected) = None;
        if let Some(at) = connected_at {
            announced = false;
            // A session that ended soon after its connect leaves the wait
            // doubling, as a failed connect does.
            if at.elapsed() >= config.steady {
                delay = backoff_min;
            }
            refused_delay = refused_min;
        }
        let mut wait = None;
        match exit {
            Exit::ReceiverGone => return,
            Exit::StreamEnded => tracing::debug!("event stream ended; reconnecting"),
            Exit::Failed(failure @ LinkFailure::Stopped { .. }) => {
                // What reaches the other machine goes now; the relay keeps
                // its port, where the chat pages still send the token, until
                // the link is dropped.
                source.disconnect();
                return stopped(failure, &shared, &tx, announced).await;
            }
            Exit::Failed(failure) => {
                tracing::debug!(kind = ?failure.kind(), "daemon link failed");
                *lock(&shared.last_error) = Some(failure);
            }
            Exit::Refused(failure) => {
                tracing::debug!(kind = ?failure.kind(), "daemon link failed");
                *lock(&shared.last_error) = Some(failure);
                wait = Some(refused_delay);
                refused_delay = next_delay(refused_delay, refused_max);
            }
        }
        if !announced {
            announced = true;
            if tx
                .send(Action::ConnectionChanged(Connection::Reconnecting))
                .await
                .is_err()
            {
                return;
            }
        }
        match wait {
            Some(wait) => tokio::time::sleep(wait).await,
            None => {
                tokio::time::sleep(delay).await;
                delay = next_delay(delay, backoff_max);
            }
        }
    }
}

/// A failure the link does not retry: it is recorded, the UI is told the
/// link is not connected (unless it was already), and the link waits until
/// it is dropped, holding what it holds then (a remote link's relay, with no
/// upstream). Opening the Workspace again makes a new link.
async fn stopped(
    failure: LinkFailure,
    shared: &Shared,
    tx: &mpsc::Sender<Action>,
    announced: bool,
) {
    tracing::debug!(kind = ?failure.kind(), "daemon link stopped");
    *lock(&shared.last_error) = Some(failure);
    if !announced
        && tx
            .send(Action::ConnectionChanged(Connection::Reconnecting))
            .await
            .is_err()
    {
        return;
    }
    std::future::pending::<()>().await;
}

/// What the link reaches its daemon through, for its whole life.
enum Source {
    /// A daemon on this computer, found through its lockfile or started.
    Local {
        home: PathBuf,
        daemon_bin: PathBuf,
        spawn: SpawnOptions,
    },
    /// A daemon on another machine, through a connector's relay.
    Remote(Box<RemoteSource>),
}

impl Source {
    /// For a daemon on another machine, its connector: a relay that cannot
    /// start stops the link.
    async fn open(config: &LinkConfig) -> Result<Source, LinkFailure> {
        match &config.daemon {
            DaemonPlace::Local {
                home,
                daemon_bin,
                spawn,
            } => Ok(Source::Local {
                home: home.clone(),
                daemon_bin: daemon_bin.clone(),
                spawn: spawn.clone(),
            }),
            DaemonPlace::Remote { remote, runtime } => {
                let expected = DaemonVersion {
                    version: config.version.clone(),
                    protocol: smithagents_core::PROTOCOL,
                };
                let connector = Connector::start(Arc::clone(remote), expected)
                    .await
                    .map_err(|e| LinkFailure::Stopped {
                        message: format!("SmithAgents could not open its local relay: {e}"),
                        kind: LinkErrorKind::Other,
                    })?;
                Ok(Source::Remote(Box::new(RemoteSource {
                    connector,
                    runtime: runtime.clone(),
                    destination: remote.config().destination.as_str().to_owned(),
                    starting: None,
                })))
            }
        }
    }

    async fn reach(&mut self, config: &LinkConfig) -> Result<Reached, Exit> {
        match self {
            Source::Local {
                home,
                daemon_bin,
                spawn,
            } => reach_local(home, daemon_bin, &config.version, spawn).await,
            Source::Remote(remote) => remote.reach(config.still_starting).await,
        }
    }

    /// The session ended: see [`Connector::pause`].
    fn pause(&mut self) {
        if let Source::Remote(remote) = self {
            remote.connector.pause();
        }
    }

    /// The link stopped: see [`Connector::disconnect`].
    fn disconnect(&mut self) {
        if let Source::Remote(remote) = self {
            remote.connector.disconnect();
        }
    }

    /// A daemon on another machine: its events stream has a silence limit,
    /// and a request that finds its connection lost ends the session. A
    /// local link has neither, as on `main`.
    fn is_remote(&self) -> bool {
        matches!(self, Source::Remote(_))
    }
}

/// A daemon on another machine.
struct RemoteSource {
    connector: Connector,
    /// The runtime's name in a sentence at the link's start
    /// ([`DaemonPlace::Remote`]) and the destination, for the sentences.
    runtime: String,
    destination: String,
    /// The first of the start's answers, in a row, that the daemon is still
    /// starting: when it came, and its log's last line.
    starting: Option<(Instant, Option<String>)>,
}

impl RemoteSource {
    /// One connect: a client on the relay, and the path the relay uses. The
    /// client is new at every connect; the one before, and its events
    /// socket, are gone with the session before.
    async fn reach(&mut self, patience: Duration) -> Result<Reached, Exit> {
        match self.connector.connect().await {
            Ok(connected) => {
                self.starting = None;
                Ok(Reached {
                    client: connected.client,
                    endpoint: Endpoint {
                        port: self.connector.relay_port(),
                        token: connected.token,
                    },
                    path: Some(connected.path),
                })
            }
            Err(error) => {
                tracing::debug!(
                    "the daemon on the other machine was not reached: {}",
                    logged_remote_error(&error)
                );
                let failure = self.failure(&error, patience);
                if error.permission_failure() || error.host_key_failure() {
                    Err(Exit::Refused(failure))
                } else {
                    Err(Exit::Failed(failure))
                }
            }
        }
    }

    /// What the link shows for `error`, and whether it tries again
    /// ([`RemoteError::retried`]): a retried error is its sentence; a
    /// daemon still starting is asked again with nothing shown but the
    /// headline, until `patience` has passed since it first said so, and
    /// then stops the link with the log's last line of that first answer;
    /// any other failure stops the link with its sentence.
    fn failure(&mut self, error: &RemoteError, patience: Duration) -> LinkFailure {
        let RemoteError::DidNotStart { exit: None, log } = error else {
            self.starting = None;
            return self.sentence(error);
        };
        let (since, first_line) = self
            .starting
            .get_or_insert_with(|| (Instant::now(), log.last().cloned()))
            .clone();
        if since.elapsed() < patience {
            return LinkFailure::Other {
                message: String::new(),
                kind: LinkErrorKind::StartFailed,
            };
        }
        // Each start after the first launched another daemon, which exited
        // and logged that one runs already: the starting daemon's own line
        // is the first answer's.
        self.sentence(&RemoteError::DidNotStart {
            exit: None,
            log: first_line.into_iter().collect(),
        })
    }

    /// A retried error's sentence, or the stop with its sentence.
    fn sentence(&self, error: &RemoteError) -> LinkFailure {
        if error.retried() {
            return LinkFailure::Other {
                message: remote_failure_text(&self.runtime, &self.destination, error),
                kind: LinkErrorKind::Unreachable,
            };
        }
        LinkFailure::Stopped {
            message: remote_failure_text(&self.runtime, &self.destination, error),
            kind: stopped_kind(error),
        }
    }
}

/// The kind of a failure the link does not retry.
fn stopped_kind(error: &RemoteError) -> LinkErrorKind {
    match error {
        RemoteError::NotInstalled | RemoteError::Unusable => LinkErrorKind::NotInstalled,
        RemoteError::Older { .. } => LinkErrorKind::Older,
        RemoteError::Newer { .. } => LinkErrorKind::Newer,
        _ => LinkErrorKind::StartFailed,
    }
}

/// A daemon reached: a client of it, what the chat tabs get, and the path
/// to a daemon on another machine (`None` on this computer).
struct Reached {
    client: Client,
    endpoint: Endpoint,
    path: Option<PathInUse>,
}

/// The daemon of `home` on this computer, started from `daemon_bin` when
/// none runs there.
async fn reach_local(
    home: &Path,
    daemon_bin: &Path,
    version: &str,
    spawn: &SpawnOptions,
) -> Result<Reached, Exit> {
    let client = ensure_daemon_with(home, daemon_bin, version, spawn)
        .await
        .map_err(|e| match e {
            EnsureError::VersionMismatch { running, expected } => {
                Exit::Failed(LinkFailure::VersionMismatch { running, expected })
            }
            EnsureError::ProtocolMismatch {
                version,
                running,
                expected,
            } => Exit::Failed(LinkFailure::protocol_mismatch(&version, running, expected)),
            // The error names what failed: the daemon binary, or a file or
            // folder of the home that the start needs.
            e => Exit::Failed(LinkFailure::Other {
                message: e.to_string(),
                kind: LinkErrorKind::StartFailed,
            }),
        })?;
    let info = read_lockfile(home)
        .map_err(unreachable)?
        .ok_or_else(|| unreachable("the daemon's lockfile is gone"))?;
    Ok(Reached {
        client,
        endpoint: Endpoint {
            port: info.port,
            token: info.token,
        },
        path: None,
    })
}

/// One connection: snapshot, subscribe, forward events until it breaks.
/// Sets `connected_at` to when `Connected` was sent.
async fn session(
    config: &LinkConfig,
    source: &mut Source,
    shared: &Shared,
    tx: &mpsc::Sender<Action>,
    connected_at: &mut Option<Instant>,
) -> Exit {
    match connect_and_forward(config, source, shared, tx, connected_at).await {
        Ok(()) => Exit::StreamEnded,
        Err(exit) => exit,
    }
}

async fn connect_and_forward(
    config: &LinkConfig,
    source: &mut Source,
    shared: &Shared,
    tx: &mpsc::Sender<Action>,
    connected_at: &mut Option<Instant>,
) -> Result<(), Exit> {
    let Reached {
        client,
        endpoint,
        path,
    } = source.reach(config).await?;
    let remote = source.is_remote();
    // The seq is read before listing, so an event between the lists and the
    // subscription is replayed rather than missed; the model drops duplicates.
    // A 410 on subscribing (events too old, or a restarted daemon) is a
    // failure like any other: the next round takes a fresh snapshot. The
    // limits status, the plugins, the tools and the secrets overview alone
    // are kept as they came: the connect does not need them, so they are
    // read at once, and each read counts as failed after 3 s.
    let fetch = async {
        let health = client.health().await?;
        let latest_seq = health.latest_seq;
        let repos = client.list_repos().await?;
        let agents = client.list_agents(false).await?;
        let intents = client.list_intents(IntentFilter::default()).await?;
        let defaults = client.agent_defaults().await?;
        let feedback = client.feedback_settings().await?;
        let ((limits, plugins), secrets) = tokio::join!(
            tools::optional_reads_at_connect(
                LIMITS_READ_TIMEOUT,
                client.limits(),
                client.plugins(),
                client.tools(),
            ),
            secrets::overview_at_connect(LIMITS_READ_TIMEOUT, client.secrets()),
        );
        let events = if remote {
            client
                .events_until_silent(Some(latest_seq), config.events_silence)
                .await?
                .boxed()
        } else {
            client.events(Some(latest_seq)).await?.boxed()
        };
        Ok::<_, ClientError>((
            health.host,
            latest_seq,
            repos,
            agents,
            intents,
            defaults,
            feedback,
            limits,
            plugins,
            secrets,
            events,
        ))
    };
    let (
        host,
        latest_seq,
        repos,
        agents,
        intents,
        defaults,
        feedback,
        limits,
        plugins,
        secrets,
        events,
    ) = match tokio::time::timeout(config.snapshot_timeout, fetch).await {
        Ok(fetched) => fetched.map_err(unreachable)?,
        Err(_) => return Err(unreachable("the daemon did not answer in time")),
    };

    send(
        tx,
        Action::Snapshot {
            agents,
            repos,
            latest_seq,
        },
    )
    .await?;
    send(tx, Action::IntentsLoaded(intents)).await?;
    send(tx, Action::AgentDefaultsLoaded(defaults)).await?;
    send(tx, Action::FeedbackSettingsLoaded(feedback)).await?;
    send_limits_at_connect(tx, limits).await?;
    let plugins_known = matches!(plugins, Action::PluginsLoaded { .. });
    send(tx, plugins).await?;
    let secrets_known = matches!(secrets, Action::SecretsLoaded(_));
    send(tx, secrets).await?;
    send(tx, Action::DaemonHostLoaded(host)).await?;
    send(tx, Action::DataPathChanged(path)).await?;
    // Commands work from here on; the UI sees `Connected` after this.
    let lost = remote.then(|| Arc::new(Notify::new()));
    *lock(&shared.connected) = Some(Live {
        client: client.clone(),
        endpoint,
        lost: lost.clone(),
    });
    *lock(&shared.last_error) = None;
    send(tx, Action::ConnectionChanged(Connection::Connected)).await?;
    *connected_at = Some(Instant::now());

    let read_limits = || {
        let (client, lost) = (client.clone(), lost.clone());
        async move {
            let read = client.limits().await;
            if let Err(e) = &read {
                tell_if_lost(e, lost.as_deref());
            }
            read
        }
    };
    let reread = |known| tools::reread(client.clone(), known);
    let reread_secrets = || secrets::reread_overview(client.clone());
    let lost_connection = async {
        match &lost {
            Some(lost) => lost.notified().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        forwarded = forward(
            events,
            config.limits_first,
            config.limits_interval,
            read_limits,
            plugins_known,
            reread,
            reread_secrets,
            tx,
            secrets_known,
        ) => forwarded,
        () = lost_connection => {
            tracing::debug!("a request found its connection to the daemon lost; reconnecting");
            Ok(())
        }
    }
}

/// Sends the limits status read at connect as `Action::LimitsLoaded`. The
/// connect does not depend on it: a read that failed is logged and sends
/// `Action::LimitsUnknown` instead, so the UI drops the status it kept from
/// an earlier connection (a daemon that restarted since may have another),
/// the link connects without a status, and the reads while connected keep
/// trying. Fails only when the UI is gone.
async fn send_limits_at_connect(
    tx: &mpsc::Sender<Action>,
    read: Result<LimitsStatus, tools::ReadFailed>,
) -> Result<(), Exit> {
    match read {
        Ok(status) => send(tx, Action::LimitsLoaded(status)).await,
        Err(e) => {
            tracing::warn!(
                "cannot read the limits status at connect, connecting without it: {}",
                e.logged()
            );
            send(tx, Action::LimitsUnknown).await
        }
    }
}

/// Forwards `events` to the UI until the stream ends, and reads the limits
/// status with `read` `first` from now and then every `every` (each at
/// least 1 ms), sending it as `Action::LimitsLoaded`: the daemon sends
/// `limits_updated` only for a real change, never because the machine's
/// numbers moved.
///
/// The events wait while a read runs, so an event published after the
/// status the read answers always reaches the UI after it (the model keeps
/// the last status it is given), and there is never more than one read at a
/// time. A read that fails or takes longer than [`LIMITS_READ_TIMEOUT`] is
/// logged and sends nothing: the last status stays, and the link stays
/// connected. The reads end with the stream.
///
/// After each `plugin_updated` event it sends, it calls `reread` with
/// whether the plugins are known (`plugins_known` until a reread answers
/// `Action::PluginsLoaded`) and sends its answer, if any: an event leaves out
/// a plugin's tools, which the daemon's other routes give. While the plugins
/// are not known, each read of the status is followed by `reread(false)`
/// too: a plugin that never runs (one without its settings, or held) sends
/// no event, and the tools would otherwise wait for one until a reconnect.
/// The events wait for a reread too, so one runs at a time, and one that
/// takes longer than [`LIMITS_READ_TIMEOUT`] sends nothing.
///
/// After each `secrets_updated` event it sends, it sends what
/// `reread_secrets` answers (the overview again), if anything, within
/// [`LIMITS_READ_TIMEOUT`]: the event says only that something changed. The
/// events wait for it as for the other reads, so a daemon that publishes
/// many in a row makes one read after another, never two at once. While
/// the overview is not known (`secrets_known` until a reread answers
/// `Action::SecretsLoaded`: false when the connect's read failed or did not
/// answer), each read of the status is followed by `reread_secrets` too,
/// once per tick: the section would otherwise say the daemon has not said
/// yet until an event, a check or a reconnect.
#[allow(clippy::too_many_arguments)]
async fn forward<R, Fut, P, PFut, S, SFut>(
    mut events: impl Stream<Item = Event> + Unpin,
    first: Duration,
    every: Duration,
    mut read: R,
    mut plugins_known: bool,
    mut reread: P,
    mut reread_secrets: S,
    tx: &mpsc::Sender<Action>,
    mut secrets_known: bool,
) -> Result<(), Exit>
where
    R: FnMut() -> Fut,
    Fut: Future<Output = Result<LimitsStatus, ClientError>>,
    P: FnMut(bool) -> PFut,
    PFut: Future<Output = Option<Action>>,
    S: FnMut() -> SFut,
    SFut: Future<Output = Option<Action>>,
{
    let shortest = Duration::from_millis(1);
    let (first, every) = (first.max(shortest), every.max(shortest));
    let mut ticks = tokio::time::interval_at(Instant::now() + first, every);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            event = events.next() => match event {
                Some(event) => {
                    let plugin = matches!(event.kind, EventKind::PluginUpdated(_));
                    let secrets = matches!(event.kind, EventKind::SecretsUpdated {});
                    send(tx, Action::Event(event)).await?;
                    if plugin {
                        plugins_known |= send_reread(reread(plugins_known), tx).await?;
                    }
                    if secrets {
                        secrets_known |= send_secrets_reread(reread_secrets(), tx).await?;
                    }
                }
                None => return Ok(()),
            },
            _ = ticks.tick() => {
                match tokio::time::timeout(LIMITS_READ_TIMEOUT, read()).await {
                    Ok(Ok(status)) => send(tx, Action::LimitsLoaded(status)).await?,
                    Ok(Err(e)) => tracing::debug!(
                        "cannot read the limits status: {}",
                        logged_client_error(&e)
                    ),
                    Err(_) => tracing::debug!(
                        "the limits status did not come in {LIMITS_READ_TIMEOUT:?}"
                    ),
                }
                if !plugins_known {
                    plugins_known = send_reread(reread(false), tx).await?;
                }
                if !secrets_known {
                    secrets_known = send_secrets_reread(reread_secrets(), tx).await?;
                }
            }
        }
    }
}

/// Sends what the reread `read` answers within [`LIMITS_READ_TIMEOUT`], if
/// anything; whether that was `Action::PluginsLoaded`.
async fn send_reread(
    read: impl Future<Output = Option<Action>>,
    tx: &mpsc::Sender<Action>,
) -> Result<bool, Exit> {
    match tokio::time::timeout(LIMITS_READ_TIMEOUT, read).await {
        Ok(Some(action)) => {
            let loaded = matches!(action, Action::PluginsLoaded { .. });
            send(tx, action).await?;
            Ok(loaded)
        }
        Ok(None) => Ok(false),
        Err(_) => {
            tracing::debug!("the tools did not come in {LIMITS_READ_TIMEOUT:?}");
            Ok(false)
        }
    }
}

/// Sends what the reread of the secrets overview `read` answers within
/// [`LIMITS_READ_TIMEOUT`], if anything; whether that was
/// `Action::SecretsLoaded`.
async fn send_secrets_reread(
    read: impl Future<Output = Option<Action>>,
    tx: &mpsc::Sender<Action>,
) -> Result<bool, Exit> {
    match tokio::time::timeout(LIMITS_READ_TIMEOUT, read).await {
        Ok(Some(action)) => {
            let loaded = matches!(action, Action::SecretsLoaded(_));
            send(tx, action).await?;
            Ok(loaded)
        }
        Ok(None) => Ok(false),
        Err(_) => {
            tracing::debug!("the secrets overview did not come in {LIMITS_READ_TIMEOUT:?}");
            Ok(false)
        }
    }
}

async fn send(tx: &mpsc::Sender<Action>, action: Action) -> Result<(), Exit> {
    tx.send(action).await.map_err(|_| Exit::ReceiverGone)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn delay_doubles_up_to_the_cap_and_never_overflows() {
        let max = Duration::from_secs(10);
        assert_eq!(
            next_delay(Duration::from_millis(500), max),
            Duration::from_secs(1)
        );
        assert_eq!(next_delay(Duration::from_secs(6), max), max);
        assert_eq!(next_delay(Duration::MAX, max), max);
    }

    /// A local link's every session resets the backoff, as on `main`; a
    /// remote link's only after 30 s connected.
    #[test]
    fn a_local_link_always_resets_its_backoff() {
        use smithagents_client::remote::{Destination, RemoteConfig, RemoteHome, SshRemote};

        let local = LinkConfig::new(
            "/path/to/home".into(),
            "/path/to/smithagentsd".into(),
            "0.1.0".into(),
        );
        assert_eq!(local.steady, Duration::ZERO);
        // An SshRemote runs nothing until it is asked.
        let remote = Arc::new(SshRemote::new(RemoteConfig {
            ssh_program: "/path/to/no-ssh".into(),
            destination: Destination::parse("dev@build.example").unwrap(),
            ssh_port: None,
            home: RemoteHome::parse("~/.smithagents").unwrap(),
            https: None,
            https_address: None,
        }));
        let remote = LinkConfig::remote(remote, "build box".into(), "0.1.0".into());
        assert_eq!(remote.steady, Duration::from_secs(30));
    }

    #[test]
    fn backoff_bounds_are_clamped() {
        let ms = Duration::from_millis;
        assert_eq!(clamp_backoff(Duration::ZERO, ms(200)), (ms(1), ms(200)));
        assert_eq!(clamp_backoff(ms(500), ms(200)), (ms(200), ms(200)));
        assert_eq!(clamp_backoff(ms(5), Duration::ZERO), (ms(1), ms(1)));
    }

    /// A status whose CPU mean is `cpu`; nothing else is known.
    fn status(cpu: f64) -> LimitsStatus {
        use smithagents_core::limits::{MachineStatus, PeriodUsage, UsageStatus};
        let at = "2026-11-28T15:00:00Z".parse().unwrap();
        let period = PeriodUsage {
            from: at,
            to: at,
            counted_tokens: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_creation_tokens: 0,
            cache_read_tokens: 0,
            cost_usd: None,
            runs: 0,
        };
        LimitsStatus {
            at,
            machine: MachineStatus {
                cpu_percent: Some(cpu),
                memory: None,
                disks: Vec::new(),
            },
            usage: UsageStatus {
                day: period.clone(),
                week: period,
            },
            plan: Vec::new(),
            holds: Vec::new(),
        }
    }

    fn event(seq: u64) -> Event {
        Event {
            seq,
            at: "2026-11-28T15:00:00Z".parse().unwrap(),
            kind: smithagents_core::event::EventKind::AgentClosed {
                agent_id: AgentId::new(),
            },
        }
    }

    /// An action as the test compares it.
    fn short(action: &Action) -> String {
        match action {
            Action::LimitsLoaded(status) => {
                format!("status {}", status.machine.cpu_percent.unwrap_or(-1.0))
            }
            Action::LimitsUnknown => "no status".to_owned(),
            Action::Event(event) => format!("event {}", event.seq),
            Action::ToolsLoaded(tools) => format!("tools {}", tools.len()),
            Action::PluginsLoaded { plugins, tools } => {
                format!("plugins {}, tools {}", plugins.len(), tools.len())
            }
            Action::SecretsLoaded(_) => "secrets".to_owned(),
            other => panic!("forward sent {other:?}"),
        }
    }

    #[tokio::test]
    async fn the_status_is_read_again_one_read_at_a_time_and_a_failure_changes_nothing() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let (events_tx, events) = futures::channel::mpsc::unbounded::<Event>();
        let (tx, mut rx) = mpsc::channel(16);
        let calls = Arc::new(AtomicUsize::new(0));
        let read = {
            let calls = calls.clone();
            let mut publisher = Some(events_tx.clone());
            move || {
                let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                let (calls, publisher) = (calls.clone(), publisher.take());
                async move {
                    match n {
                        // An event comes in while the first read runs, which
                        // takes three ticks: it reaches the UI after the
                        // read's status, and no second read starts meanwhile.
                        1 => {
                            let publisher = publisher.expect("the first read");
                            publisher.unbounded_send(event(1)).unwrap();
                            tokio::time::sleep(Duration::from_millis(30)).await;
                            assert_eq!(calls.load(Ordering::SeqCst), 1, "two reads at once");
                            Ok(status(1.0))
                        }
                        2 => Err(ClientError::Api {
                            status: 500,
                            code: "internal".into(),
                            message: "the store failed".into(),
                        }),
                        // Given up on after the read limit.
                        3 => std::future::pending().await,
                        n => Ok(status(n as f64)),
                    }
                }
            }
        };
        // The first read waits longer than the ones after it, as the first
        // after a connect waits for the daemon's second sample.
        let first = Duration::from_millis(200);
        let every = Duration::from_millis(10);
        let start = Instant::now();
        let mut publisher = Some(events_tx);
        let ui = async {
            // Until the event and the fourth read's status have both come.
            // Their order is not fixed: once a read has run long, a tick and
            // the event can be ready together, and either goes first.
            let mut seen: Vec<String> = Vec::new();
            while !(seen.iter().any(|s| s == "event 1") && seen.iter().any(|s| s == "status 4")) {
                let action = short(&rx.recv().await.expect("the link goes on"));
                if seen.is_empty() {
                    assert!(
                        start.elapsed() >= first,
                        "the first read came after {:?}",
                        start.elapsed()
                    );
                }
                if action == "status 4" {
                    // The fourth read waited for the third to be given up on.
                    assert!(
                        start.elapsed() >= LIMITS_READ_TIMEOUT,
                        "{:?}",
                        start.elapsed()
                    );
                }
                seen.push(action);
            }
            // The link is still connected after the refused and the
            // unanswered read: an event still passes, then the stream ends.
            let publisher = publisher.take().unwrap();
            publisher.unbounded_send(event(2)).unwrap();
            drop(publisher);
            loop {
                let action = short(&rx.recv().await.expect("the link goes on"));
                if action == "event 2" {
                    break;
                }
            }
            seen
        };
        // Bounded: should the forwarding end early, the UI would wait for
        // ever.
        let both = async {
            tokio::join!(
                forward(
                    events,
                    first,
                    every,
                    read,
                    true,
                    |_| async { None },
                    || async { None },
                    &tx,
                    true
                ),
                ui
            )
        };
        let (forwarded, seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the UI saw the actions it waits for");
        // The event published during the first read came after its status.
        assert_eq!(seen[0], "status 1", "{seen:?}");
        // The refused read (2) and the one that never answered (3) sent
        // nothing: the status of the first stays until the fourth.
        let statuses: Vec<&str> = seen
            .iter()
            .map(String::as_str)
            .filter(|s| s.starts_with("status"))
            .collect();
        assert_eq!(statuses[..2], ["status 1", "status 4"], "{seen:?}");
        assert!(
            matches!(forwarded, Ok(())),
            "the forwarding, and its reads, end with the stream"
        );
    }

    /// A remote link is told when a request's connection could not be made
    /// (it then connects again); an answer that says no is not that, and a
    /// local link is told nothing.
    #[tokio::test]
    async fn only_a_lost_connection_is_told_and_only_to_a_remote_link() {
        let nothing_there = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let refused = reqwest::Client::new()
            .get(format!("http://127.0.0.1:{nothing_there}/v1/limits"))
            .send()
            .await
            .unwrap_err();
        assert!(refused.is_connect(), "{refused}");
        let refused = ClientError::Http(refused);
        let unauthorized = ClientError::Api {
            status: 401,
            code: "unauthorized".into(),
            message: "missing or invalid token".into(),
        };
        assert!(connection_lost(&refused));
        assert!(!connection_lost(&unauthorized));

        let lost = Notify::new();
        tell_if_lost(&unauthorized, Some(&lost));
        assert!(lost.notified().now_or_never().is_none(), "told of a 401");
        tell_if_lost(&refused, Some(&lost));
        assert!(lost.notified().now_or_never().is_some(), "not told");
        // A local link has nothing to tell: nothing happens.
        tell_if_lost(&refused, None);
    }

    #[tokio::test]
    async fn a_read_that_fails_at_connect_clears_the_status_and_the_link_still_connects() {
        // Each part has a channel of its own, so none reads what another
        // sent.
        let (tx, mut rx) = mpsc::channel(16);
        let refused = Err(ClientError::Api {
            status: 500,
            code: "store_error".into(),
            message: "the store failed".into(),
        });
        let connect = send_limits_at_connect(&tx, refused.map_err(tools::ReadFailed::from)).await;
        if let Err(Exit::Failed(failure)) = &connect {
            panic!("the connect failed: {}", failure.message());
        }
        assert!(connect.is_ok(), "the connect goes on");
        assert_eq!(short(&rx.try_recv().unwrap()), "no status");
        assert!(rx.try_recv().is_err(), "nothing else is sent");

        // The reads while connected keep trying: the first that succeeds
        // sends the status. The next would come an hour later, so the
        // forwarding ends with one read however long anything takes.
        let (tx, mut rx) = mpsc::channel(16);
        let (events_tx, events) = futures::channel::mpsc::unbounded::<Event>();
        let read = || async { Ok(status(7.0)) };
        let ui = async {
            let first = short(&rx.recv().await.expect("the link goes on"));
            drop(events_tx);
            first
        };
        let (soon, hour) = (Duration::from_millis(10), Duration::from_secs(3600));
        let both = async {
            tokio::join!(
                forward(
                    events,
                    soon,
                    hour,
                    read,
                    true,
                    |_| async { None },
                    || async { None },
                    &tx,
                    true
                ),
                ui
            )
        };
        let (forwarded, first) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("a read while connected sent the status");
        assert_eq!(first, "status 7");
        assert!(matches!(forwarded, Ok(())));
        assert!(rx.try_recv().is_err(), "one read");

        // A read that succeeds at connect sends its status.
        let (tx, mut rx) = mpsc::channel(16);
        let connect = send_limits_at_connect(&tx, Ok(status(1.0))).await;
        assert!(connect.is_ok());
        assert_eq!(short(&rx.try_recv().unwrap()), "status 1");
        assert!(rx.try_recv().is_err(), "nothing else is sent");
    }

    /// The GitHub plugin, ready, with no resource, as an event carries it.
    fn github() -> smithagents_core::plugin::PluginStatus {
        serde_json::from_value(serde_json::json!({
            "id": "github", "name": "GitHub", "version": "0.1.0", "host": "dylib",
            "builtin": true, "enabled": true, "state": {"kind": "ready"},
            "hosts": [], "secrets": [], "settings": [], "resources": []
        }))
        .unwrap()
    }

    /// A `plugin_updated` event of [`github`].
    fn plugin_event(seq: u64) -> Event {
        Event {
            seq,
            at: "2026-11-29T10:00:00Z".parse().unwrap(),
            kind: smithagents_core::event::EventKind::PluginUpdated(github()),
        }
    }

    /// The GitHub plugin's Issues tool.
    fn issues_tool() -> smithagents_core::plugin::ToolInfo {
        use smithagents_core::plugin::{PluginState, SortInfo, ToolInfo, ViewInfo};
        ToolInfo {
            id: "github:issues".into(),
            plugin_id: "github".into(),
            tool_id: "issues".into(),
            label: "Issues".into(),
            icon: None,
            placement: "bottom".into(),
            view: ViewInfo {
                id: "issue".into(),
                resource: "issue".into(),
                columns: vec!["title".into()],
                sort: SortInfo {
                    by: "updated_at".into(),
                    dir: "desc".into(),
                },
                filters: Vec::new(),
                filter: None,
                children: None,
            },
            state: PluginState::Ready,
        }
    }

    /// Forwards `events`, the plugins known or not and `reread` after each
    /// plugin event, with no limits read (the first would come an hour
    /// later) and no secrets read; returns what reached the UI, in order,
    /// once the stream ended.
    async fn forwarded<P, Fut>(events: Vec<Event>, known: bool, reread: P) -> Vec<String>
    where
        P: FnMut(bool) -> Fut,
        Fut: Future<Output = Option<Action>>,
    {
        forwarded_actions(events, known, reread, || async { None })
            .await
            .iter()
            .map(short)
            .collect()
    }

    /// [`forwarded`], with `reread_secrets` after each secrets event, the
    /// actions as they were sent.
    async fn forwarded_actions<P, Fut, S, SFut>(
        events: Vec<Event>,
        known: bool,
        reread: P,
        reread_secrets: S,
    ) -> Vec<Action>
    where
        P: FnMut(bool) -> Fut,
        Fut: Future<Output = Option<Action>>,
        S: FnMut() -> SFut,
        SFut: Future<Output = Option<Action>>,
    {
        let (tx, mut rx) = mpsc::channel(16);
        let hour = Duration::from_secs(3600);
        let read = || async { Ok(status(1.0)) };
        let forwarding = forward(
            futures::stream::iter(events),
            hour,
            hour,
            read,
            known,
            reread,
            reread_secrets,
            &tx,
            true,
        );
        let forwarded = tokio::time::timeout(Duration::from_secs(10), forwarding)
            .await
            .expect("the forwarding ends with the stream");
        assert!(matches!(forwarded, Ok(())));
        let mut seen = Vec::new();
        while let Ok(action) = rx.try_recv() {
            seen.push(action);
        }
        seen
    }

    /// A reread that records the `known` of each call in `calls` and answers
    /// the n-th call (from 1) with `answer(n)`.
    fn recording_reread(
        calls: &Rc<RefCell<Vec<bool>>>,
        answer: impl Fn(usize) -> Option<Action>,
    ) -> impl FnMut(bool) -> std::future::Ready<Option<Action>> {
        let calls = calls.clone();
        move |known| {
            calls.borrow_mut().push(known);
            let n = calls.borrow().len();
            std::future::ready(answer(n))
        }
    }

    #[tokio::test]
    async fn a_plugin_event_is_followed_by_a_fresh_read_of_the_tools() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        // The first read answers; the second fails, and sends nothing.
        let reread = recording_reread(&calls, |n| {
            (n == 1).then(|| Action::ToolsLoaded(vec![issues_tool()]))
        });
        let events = vec![plugin_event(1), event(2), plugin_event(3)];
        let seen = forwarded(events, true, reread).await;
        assert_eq!(seen, ["event 1", "tools 1", "event 2", "event 3"]);
        assert_eq!(*calls.borrow(), [true, true], "one read per plugin event");
    }

    #[tokio::test]
    async fn while_the_plugins_are_unknown_a_reread_asks_for_them_too() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let reread = recording_reread(&calls, |n| {
            (n == 1).then(|| Action::PluginsLoaded {
                plugins: Vec::new(),
                tools: vec![issues_tool()],
            })
        });
        let seen = forwarded(vec![plugin_event(1), plugin_event(2)], false, reread).await;
        assert_eq!(seen, ["event 1", "plugins 0, tools 1", "event 2"]);
        assert_eq!(*calls.borrow(), [false, true], "known from the load on");

        // A read that fails leaves them unknown.
        let calls = Rc::new(RefCell::new(Vec::new()));
        let reread = recording_reread(&calls, |_| None);
        let seen = forwarded(vec![plugin_event(1), plugin_event(2)], false, reread).await;
        assert_eq!(seen, ["event 1", "event 2"]);
        assert_eq!(*calls.borrow(), [false, false]);
    }

    #[tokio::test]
    async fn plugins_left_unknown_at_connect_are_read_again_with_the_status() {
        // No event comes: a plugin that never runs sends none.
        let calls = Rc::new(RefCell::new(Vec::new()));
        let reread = recording_reread(&calls, |_| {
            Some(Action::PluginsLoaded {
                plugins: Vec::new(),
                tools: vec![issues_tool()],
            })
        });
        let (tx, mut rx) = mpsc::channel(16);
        let (events_tx, events) = futures::channel::mpsc::unbounded::<Event>();
        let read = || async { Ok(status(1.0)) };
        let ui = async {
            // The first tick's status and plugins, then the second tick's
            // status alone: the plugins are known from the first on.
            let mut seen = Vec::new();
            while seen.len() < 3 {
                seen.push(short(&rx.recv().await.expect("the link goes on")));
            }
            drop(events_tx);
            seen
        };
        let every = Duration::from_millis(10);
        let both = async {
            tokio::join!(
                forward(
                    events,
                    every,
                    every,
                    read,
                    false,
                    reread,
                    || async { None },
                    &tx,
                    true
                ),
                ui
            )
        };
        let (forwarded, seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the ticks sent the status and the plugins");
        assert_eq!(seen, ["status 1", "plugins 0, tools 1", "status 1"]);
        assert_eq!(*calls.borrow(), [false], "one read, while unknown");
        assert!(matches!(forwarded, Ok(())));
    }

    #[tokio::test]
    async fn a_reread_that_does_not_answer_sends_nothing_and_the_events_go_on() {
        use crate::model::ShellModel;

        let start = Instant::now();
        let reread = |_| std::future::pending::<Option<Action>>();
        let sent = forwarded_actions(vec![plugin_event(1), event(2)], true, reread, || async {
            None
        })
        .await;
        assert!(
            start.elapsed() >= LIMITS_READ_TIMEOUT,
            "given up on after {:?}",
            start.elapsed()
        );
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert_eq!(seen, ["event 1", "event 2"], "the event after it passes");

        // The model keeps the tools it held.
        let mut model = ShellModel::new();
        model.apply(Action::Snapshot {
            agents: Vec::new(),
            repos: Vec::new(),
            latest_seq: 0,
        });
        model.apply(Action::PluginsLoaded {
            plugins: vec![github()],
            tools: vec![issues_tool()],
        });
        for action in sent {
            model.apply(action);
        }
        assert_eq!(model.plugins().tools(), [issues_tool()]);
    }

    /// A `secrets_updated` event.
    fn secrets_event(seq: u64) -> Event {
        Event {
            seq,
            at: "2026-11-29T10:00:00Z".parse().unwrap(),
            kind: EventKind::SecretsUpdated {},
        }
    }

    /// An overview with nothing in it.
    fn empty_overview() -> smithagents_core::secrets::SecretsOverview {
        serde_json::from_value(serde_json::json!({
            "file": {"state": "missing", "message": null},
            "providers": [], "plugins": [], "agent_env": [], "unused": []
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn a_secrets_event_is_followed_by_the_overview_the_reread_answers() {
        let calls = Rc::new(std::cell::Cell::new(0));
        // The first read answers; the second fails, and sends nothing.
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                calls.set(calls.get() + 1);
                std::future::ready(
                    (calls.get() == 1).then(|| Action::SecretsLoaded(empty_overview())),
                )
            }
        };
        let events = vec![secrets_event(1), event(2), secrets_event(3)];
        let sent = forwarded_actions(events, true, |_| async { None }, reread_secrets).await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert_eq!(seen, ["event 1", "secrets", "event 2", "event 3"]);
        assert_eq!(calls.get(), 2, "one read per secrets event");

        // A read that never answers is given up on, and the next event
        // passes.
        let start = Instant::now();
        let reread_secrets = || std::future::pending::<Option<Action>>();
        let sent = forwarded_actions(
            vec![secrets_event(1), event(2)],
            true,
            |_| async { None },
            reread_secrets,
        )
        .await;
        assert!(
            start.elapsed() >= LIMITS_READ_TIMEOUT,
            "given up on after {:?}",
            start.elapsed()
        );
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert_eq!(seen, ["event 1", "event 2"], "the event after it passes");
    }

    /// Forwards no event, the overview known or not, with the status read
    /// every 10 ms and `reread_secrets` after each read while the overview is
    /// not known, until the UI has seen `statuses` statuses; returns every
    /// action sent, in order, and how many times the status was read.
    async fn ticked<S, SFut>(
        statuses: usize,
        secrets_known: bool,
        reread_secrets: S,
    ) -> (Vec<Action>, usize)
    where
        S: FnMut() -> SFut,
        SFut: Future<Output = Option<Action>>,
    {
        let reads = Rc::new(std::cell::Cell::new(0));
        let read = {
            let reads = reads.clone();
            move || {
                reads.set(reads.get() + 1);
                async { Ok(status(1.0)) }
            }
        };
        let (tx, mut rx) = mpsc::channel(16);
        let (events_tx, events) = futures::channel::mpsc::unbounded::<Event>();
        let ui = async {
            let mut seen = Vec::new();
            while seen
                .iter()
                .filter(|action| matches!(action, Action::LimitsLoaded(_)))
                .count()
                < statuses
            {
                seen.push(rx.recv().await.expect("the link goes on"));
            }
            drop(events_tx);
            seen
        };
        let every = Duration::from_millis(10);
        let both = async {
            tokio::join!(
                forward(
                    events,
                    every,
                    every,
                    read,
                    true,
                    |_| async { None },
                    reread_secrets,
                    &tx,
                    secrets_known
                ),
                ui
            )
        };
        let (forwarded, mut seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the ticks sent the statuses");
        assert!(matches!(forwarded, Ok(())));
        // A tick that ran as the stream ended sent its actions too.
        while let Ok(action) = rx.try_recv() {
            seen.push(action);
        }
        (seen, reads.get())
    }

    #[tokio::test]
    async fn an_overview_the_connect_could_not_read_is_read_again_with_the_status() {
        use crate::model::ShellModel;

        // The read at connect fails: the link connects without the overview.
        let refused = async {
            Err(ClientError::Api {
                status: 500,
                code: "internal".into(),
                message: "the store failed".into(),
            })
        };
        let at_connect = secrets::overview_at_connect(Duration::from_millis(20), refused).await;
        assert_eq!(at_connect, Action::SecretsUnknown);
        let known = matches!(at_connect, Action::SecretsLoaded(_));

        // The next tick reads it again after the status, and the model has
        // it; from then on it is known, and a tick reads the status alone.
        let calls = Rc::new(std::cell::Cell::new(0));
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                calls.set(calls.get() + 1);
                std::future::ready(Some(Action::SecretsLoaded(empty_overview())))
            }
        };
        let (sent, _) = ticked(3, known, reread_secrets).await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert_eq!(
            seen[..4],
            ["status 1", "secrets", "status 1", "status 1"],
            "{seen:?}"
        );
        assert_eq!(calls.get(), 1, "read again once: {seen:?}");
        let mut model = ShellModel::new();
        model.apply(Action::Snapshot {
            agents: Vec::new(),
            repos: Vec::new(),
            latest_seq: 0,
        });
        model.apply(at_connect);
        assert_eq!(model.secrets(), None);
        for action in sent {
            model.apply(action);
        }
        assert_eq!(model.secrets(), Some(&empty_overview()));

        // A daemon whose overview keeps failing is asked once per tick, and
        // never more: each read of the status is followed by one read of the
        // overview, one at a time.
        let calls = Rc::new(std::cell::Cell::new(0));
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                calls.set(calls.get() + 1);
                std::future::ready(None)
            }
        };
        let (sent, reads) = ticked(3, false, reread_secrets).await;
        assert!(reads >= 3, "{reads}");
        assert_eq!(calls.get(), reads, "one read of the overview per tick");
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.iter().all(|action| action == "status 1"), "{seen:?}");

        // A known overview is never read on a tick.
        let calls = Rc::new(std::cell::Cell::new(0));
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                calls.set(calls.get() + 1);
                std::future::ready(None)
            }
        };
        ticked(3, true, reread_secrets).await;
        assert_eq!(calls.get(), 0);
    }
}
