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

use std::collections::BTreeSet;
use std::fmt;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use futures::{FutureExt as _, Stream, StreamExt};
use smithagents_client::remote::{Connector, PathInUse, Remote, RemoteError};
use smithagents_client::{
    ensure_daemon_with, Client, ClientError, EnsureError, EventStreamError, FeedbackFile,
    ReplyChunk, SpawnOptions,
};
use smithagents_core::agent::{
    AddSourceControl, Agent, CreateAgentRequest, DeliverAnswer, Isolation, Repo,
};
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

mod chat;
mod hosts;
mod monitors;
mod programs;
mod secrets;
mod sign_ins;
mod tools;
mod vocabulary;

pub use chat::{ChatCommands, ReplyChunks};
pub use hosts::HostCommands;
pub use monitors::MonitorCommands;
pub use programs::{ProgramAnswer, ProgramCommands};
pub use secrets::{SecretAnswer, SecretCommands};
pub use sign_ins::{AssignError, AssignStep, SignInAnswer, SignInCommands};
use tools::Reread;
pub use tools::ToolCommands;
pub use vocabulary::{VocabularyCommands, VocabularySaved};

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
        ClientError::Timeout => "the request timed out".to_owned(),
        ClientError::Connect(_) => "the connection could not be made".to_owned(),
        ClientError::Transport(_)
        | ClientError::Decode { .. }
        | ClientError::ResponseTooLarge { .. }
        | ClientError::InvalidPathSegment => "the request failed".to_owned(),
        ClientError::WebSocket(_) | ClientError::EventsHandshakeTooLarge => {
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
        RemoteError::OperationInProgress => {
            "another remote daemon operation is already in progress"
        }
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
    /// Whether the secrets overview, the sign-ins overview and the programs
    /// status are known (read at connect, by a reread, or by a command's
    /// read), whoever asked: the limits ticks reread one only while it is
    /// not. They belong to this connection: a command that started on an
    /// earlier one marks only that one's flags.
    secrets_known: Arc<AtomicBool>,
    sign_ins_known: Arc<AtomicBool>,
    programs_known: Arc<AtomicBool>,
}

impl Live {
    /// The secrets overview's reread, ticking on this connection's own flag.
    fn secrets_read<F>(&self, reread: F) -> OverviewRead<F> {
        OverviewRead::shared(reread, Arc::clone(&self.secrets_known))
    }

    /// The sign-ins overview's reread, ticking on this connection's own flag.
    fn sign_ins_read<F>(&self, reread: F) -> OverviewRead<F> {
        OverviewRead::shared(reread, Arc::clone(&self.sign_ins_known))
    }

    /// The programs status's reread, ticking on this connection's own flag.
    fn programs_read<F>(&self, reread: F) -> OverviewRead<F> {
        OverviewRead::shared(reread, Arc::clone(&self.programs_known))
    }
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
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl DaemonLink {
    /// Starts the link thread. The receiver yields what the UI must apply:
    /// `Snapshot`, `IntentsLoaded`, `AgentDefaultsLoaded`, `FeedbackSettingsLoaded`,
    /// `LimitsLoaded` (`LimitsUnknown` when the limits status cannot be read),
    /// `PluginsLoaded` (`PluginsUnknown` when the plugins or their tools
    /// cannot be read), `SecretsLoaded` (`SecretsUnknown` when the secrets
    /// overview cannot be read), `SignInsLoaded` (`SignInsUnknown` when the
    /// sign-ins overview cannot be read), `ProgramsLoaded` (`ProgramsUnknown`
    /// when the programs status cannot be read), `DaemonHostLoaded`, `DataPathChanged`
    /// (`None` for a daemon on this computer), `ConnectionChanged(Connected)`,
    /// then daemon events, each `plugin_updated` followed by `ToolsLoaded`
    /// (`PluginsLoaded` while the plugins are not known), each
    /// `secrets_updated` by `SecretsLoaded`, each `sign_ins_updated` by
    /// `SignInsLoaded` and each `programs_updated` by `ProgramsLoaded`, when
    /// that read succeeds, with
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
    /// # Errors
    /// Returns an error if the link's Tokio runtime or OS thread cannot be created.
    pub fn start(config: LinkConfig) -> io::Result<(DaemonLink, mpsc::Receiver<Action>)> {
        let (tx, rx) = mpsc::channel(CHANNEL_CAPACITY);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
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
                })?
        };
        let link = DaemonLink {
            cmd: Commander {
                shared: shared.clone(),
                handle,
                tx,
            },
            shared,
            stop,
            thread: Mutex::new(Some(thread)),
        };
        Ok((link, rx))
    }

    /// Stops the link thread and returns its join handle so a caller can
    /// join it off the UI thread.
    pub(crate) fn begin_shutdown(&self) -> Option<JoinHandle<()>> {
        // `notify_one` stores a permit, so this works even before the loop polls.
        self.stop.notify_one();
        lock(&self.thread).take()
    }

    /// Signals the link thread to stop and joins it off the calling thread.
    pub fn detach_shutdown(self) -> impl Future<Output = ()> + Send + 'static {
        let thread = self.begin_shutdown();
        async move {
            let Some(thread) = thread else {
                return;
            };
            let (tx, rx) = futures::channel::oneshot::channel::<()>();
            if std::thread::Builder::new()
                .name("smithagents-link-reap".into())
                .spawn(move || {
                    let _ = thread.join();
                    let _ = tx.send(());
                })
                .is_err()
            {
                return;
            }
            let _ = rx.await;
        }
    }

    /// Stops the link thread and waits for it. The daemon is left running.
    pub fn shutdown(self) {
        if let Some(thread) = self.begin_shutdown() {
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
        lock(&self.thread).as_ref().is_none_or(|t| t.is_finished())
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
        self.create_agent_isolated(repo_id, None)
    }

    /// [`DaemonLink::create_agent`] with the isolation the agent is to have;
    /// `None` leaves it to the daemon's default.
    pub fn create_agent_isolated(
        &self,
        repo_id: RepoId,
        isolation: Option<Isolation>,
    ) -> impl Future<Output = Result<Agent, LinkError>> + Send + 'static {
        self.cmd.clone().run(move |c, _| async move {
            Ok(c.create_agent_with(&CreateAgentRequest {
                repo_id,
                base: None,
                program: None,
                isolation,
                sandbox: None,
            })
            .await?)
        })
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

    /// Closes `id`, discarding a container agent's work that was not delivered.
    pub fn close_agent_discarding(
        &self,
        id: AgentId,
    ) -> impl Future<Output = Result<(), LinkError>> + Send + 'static {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.close_agent_discarding(id).await?) })
    }

    /// Pushes a container agent's branch (`POST /v1/agents/{id}/deliver`).
    pub fn deliver_agent(
        &self,
        id: AgentId,
    ) -> impl Future<Output = Result<DeliverAnswer, LinkError>> + Send + 'static {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.deliver_agent(id).await?) })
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
    /// Creates an agent in `repo_id` with `isolation`; `None` leaves it to the
    /// daemon's default.
    fn create_agent(
        &self,
        repo_id: RepoId,
        isolation: Option<Isolation>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>>;
    fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>>;
    /// Closes `id`, discarding a container agent's work that was not delivered.
    fn close_agent_discarding(&self, id: AgentId)
        -> LocalBoxFuture<'static, Result<(), LinkError>>;
    /// Pushes a container agent's branch (`POST /v1/agents/{id}/deliver`).
    fn deliver_agent(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>>;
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
    fn create_agent(
        &self,
        repo_id: RepoId,
        isolation: Option<Isolation>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        DaemonLink::create_agent_isolated(self, repo_id, isolation).boxed_local()
    }

    fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        DaemonLink::close_agent(self, id).boxed_local()
    }

    fn close_agent_discarding(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        DaemonLink::close_agent_discarding(self, id).boxed_local()
    }

    fn deliver_agent(
        &self,
        id: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
        DaemonLink::deliver_agent(self, id).boxed_local()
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
    /// The flag a command sets when its read of the secrets overview
    /// answers: the current connection's (a throwaway one while not
    /// connected).
    fn secrets_known(&self) -> Arc<AtomicBool> {
        lock(&self.shared.connected)
            .as_ref()
            .map_or_else(Arc::default, |live| Arc::clone(&live.secrets_known))
    }

    /// The flag a command sets when its read of the sign-ins overview
    /// answers: the current connection's (a throwaway one while not
    /// connected).
    fn sign_ins_known(&self) -> Arc<AtomicBool> {
        lock(&self.shared.connected)
            .as_ref()
            .map_or_else(Arc::default, |live| Arc::clone(&live.sign_ins_known))
    }

    /// The flag a command sets when its answer is the programs status: the
    /// current connection's (a throwaway one while not connected).
    fn programs_known(&self) -> Arc<AtomicBool> {
        lock(&self.shared.connected)
            .as_ref()
            .map_or_else(Arc::default, |live| Arc::clone(&live.programs_known))
    }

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

    /// Like [`run`](Self::run) for a request whose answer streams: runs
    /// `opening` on the link's runtime and answers, once it has opened, with
    /// the chunks that follow. A caller that drops this future before it
    /// answers ends the request at once.
    async fn stream<S, F, Fut>(self, opening: F) -> Result<ReplyChunks, LinkError>
    where
        S: Stream<Item = Result<ReplyChunk, ClientError>> + Unpin + Send + 'static,
        F: FnOnce(Client) -> Fut,
        Fut: Future<Output = Result<S, ClientError>> + Send + 'static,
    {
        let (client, lost) = lock(&self.shared.connected)
            .as_ref()
            .map(|live| (live.client.clone(), live.lost.clone()))
            .ok_or(LinkError::NotConnected)?;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (answer, answered) = futures::channel::oneshot::channel();
        self.handle
            .spawn(chat::open_and_forward(opening(client), answer, tx, lost));
        match answered.await {
            Ok(Ok(())) => Ok(futures::stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed_local()),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(LinkError::Stopped),
        }
    }
}

/// Whether a request's failure says its connection was lost: it could not
/// be made, or it ended before the whole answer came. A time limit that
/// passed is not that.
fn connection_lost(error: &ClientError) -> bool {
    error.is_connection_lost()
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
        if let Some(thread) = self.begin_shutdown() {
            let _ = thread.join();
        }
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
        }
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
        tokio::time::sleep(delay).await;
        delay = next_delay(delay, backoff_max);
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
                    schema_hash: Some(smithagents_core::WIRE_SCHEMA_HASH.to_owned()),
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
                Err(Exit::Failed(failure))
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
        RemoteError::SshFailed { .. } | RemoteError::ForwardFailed { .. } => {
            LinkErrorKind::Unreachable
        }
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
    // limits status, the plugins, the tools, the secrets overview, the
    // sign-ins overview and the programs status alone are kept as they came:
    // the connect does not need them, so they are read at once, and each
    // read counts as failed after 3 s.
    let fetch = async {
        let health = client.health().await?;
        let latest_seq = health.latest_seq;
        let repos = client.list_repos().await?;
        let agents = client.list_agents(false).await?;
        let intents = client.list_intents(IntentFilter::default()).await?;
        let defaults = client.agent_defaults().await?;
        let feedback = client.feedback_settings().await?;
        let ((limits, plugins), secrets, sign_ins, programs) = tokio::join!(
            tools::optional_reads_at_connect(
                LIMITS_READ_TIMEOUT,
                client.limits(),
                client.plugins(),
                client.tools(),
            ),
            secrets::overview_at_connect(LIMITS_READ_TIMEOUT, client.secrets()),
            sign_ins::overview_at_connect(LIMITS_READ_TIMEOUT, client.sign_ins()),
            programs::status_at_connect(LIMITS_READ_TIMEOUT, client.programs()),
        );
        let events = if remote {
            client
                .events_until_silent(Some(latest_seq), config.events_silence)
                .await?
        } else {
            client.events(Some(latest_seq)).await?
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
            sign_ins,
            programs,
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
        sign_ins,
        programs,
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
    let sign_ins_known = matches!(sign_ins, Action::SignInsLoaded(_));
    send(tx, sign_ins).await?;
    let programs_known = matches!(programs, Action::ProgramsLoaded(_));
    send(tx, programs).await?;
    send(tx, Action::DaemonHostLoaded(host)).await?;
    send(tx, Action::DataPathChanged(path)).await?;
    // Commands work from here on; the UI sees `Connected` after this.
    let lost = remote.then(|| Arc::new(Notify::new()));
    // This connect's own reading, in the flags the commands set too.
    let live = Live {
        client: client.clone(),
        endpoint,
        lost: lost.clone(),
        secrets_known: Arc::new(AtomicBool::new(secrets_known)),
        sign_ins_known: Arc::new(AtomicBool::new(sign_ins_known)),
        programs_known: Arc::new(AtomicBool::new(programs_known)),
    };
    let secrets = live.secrets_read({
        let client = client.clone();
        move || secrets::reread_overview(client.clone())
    });
    let sign_ins = live.sign_ins_read({
        let client = client.clone();
        move || sign_ins::reread_overview(client.clone())
    });
    let programs = live.programs_read({
        let client = client.clone();
        move || programs::reread_status(client.clone())
    });
    *lock(&shared.connected) = Some(live);
    *lock(&shared.last_error) = None;
    send(tx, Action::ConnectionChanged(Connection::Connected)).await?;
    *connected_at = Some(Instant::now());

    let read_limits = {
        let (client, lost) = (client.clone(), lost.clone());
        move || {
            let (client, lost) = (client.clone(), lost.clone());
            async move {
                let read = client.limits().await;
                if let Err(e) = &read {
                    tell_if_lost(e, lost.as_deref());
                }
                read
            }
        }
    };
    let reread = {
        let client = client.clone();
        move |known, named| tools::reread(client.clone(), known, named)
    };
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
            secrets,
            sign_ins,
            programs,
            tx,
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

async fn wait_cancel(cancel: &mut tokio::sync::watch::Receiver<bool>) {
    if *cancel.borrow() {
        return;
    }
    while cancel.changed().await.is_ok() {
        if *cancel.borrow() {
            return;
        }
    }
}

fn log_stream_error(err: &EventStreamError) {
    match err {
        EventStreamError::Lagged => tracing::debug!(
            "the daemon closed the event stream because this subscriber lagged; \
             resubscribe with the last seen seq"
        ),
        // The close's reason, an undecodable frame's error and a transport
        // failure are the daemon's or the library's words: the log says a
        // fixed sentence, with the close code only.
        EventStreamError::Closed { code, .. } => {
            tracing::debug!(code, "the daemon closed the event stream");
        }
        EventStreamError::Silent(silence) => tracing::debug!(
            "no frame on the event stream for {silence:?}: its connection counts as dropped"
        ),
        EventStreamError::Decode(_) => {
            tracing::warn!("ending the event stream: an event could not be decoded");
        }
        EventStreamError::UnexpectedBinary => {
            tracing::warn!("ending the event stream: unexpected binary message");
        }
        EventStreamError::Transport(_) => {
            tracing::warn!("the event stream failed");
        }
    }
}

/// One overview's reread, and whether the connect knew the overview: what
/// `forward` needs of the secrets overview and of the sign-ins overview
/// alike, in one argument.
struct OverviewRead<F> {
    reread: F,
    known: Arc<AtomicBool>,
}

impl<F> OverviewRead<F> {
    #[cfg(test)]
    fn new(reread: F, known: bool) -> Self {
        Self::shared(reread, Arc::new(AtomicBool::new(known)))
    }

    /// With the flag the link's commands set too, so a read any of them
    /// made counts.
    fn shared(reread: F, known: Arc<AtomicBool>) -> Self {
        Self { reread, known }
    }
}

/// What wakes one overview's reread task, and whether the overview is
/// known (the connect's read answered, or a reread since).
#[derive(Clone)]
struct Wake {
    dirty: Arc<AtomicBool>,
    notify: Arc<Notify>,
    known: Arc<AtomicBool>,
}

impl Wake {
    fn new(known: Arc<AtomicBool>) -> Self {
        Self {
            dirty: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(Notify::new()),
            known,
        }
    }

    /// Asks for one reread (asks that arrive meanwhile are one more).
    fn mark(&self) {
        self.dirty.store(true, Ordering::Release);
        self.notify.notify_one();
    }

    /// Asks for a reread while the overview is not known.
    fn mark_if_unknown(&self) {
        if !self.known.load(Ordering::Acquire) {
            self.mark();
        }
    }
}

/// The single-flight coalescing task of one overview: it rereads when
/// `wake` is marked, one read at a time and each within
/// `LIMITS_READ_TIMEOUT`, and sends the action a read answers; `is_loaded`
/// says which actions mean the overview is known. It ends when `cancel`
/// says so or the UI is gone.
fn spawn_overview_reread<F, Fut>(
    name: &'static str,
    mut reread: F,
    wake: Wake,
    tx: mpsc::Sender<Action>,
    mut cancel: tokio::sync::watch::Receiver<bool>,
    is_loaded: fn(&Action) -> bool,
) -> tokio::task::JoinHandle<()>
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = Option<Action>> + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            if !wake.dirty.swap(false, Ordering::AcqRel) {
                tokio::select! {
                    () = wake.notify.notified() => {}
                    () = wait_cancel(&mut cancel) => return,
                }
                continue;
            }
            let res = tokio::select! {
                r = tokio::time::timeout(LIMITS_READ_TIMEOUT, reread()) => r,
                () = wait_cancel(&mut cancel) => return,
            };
            match res {
                Ok(Some(action)) => {
                    if is_loaded(&action) {
                        wake.known.store(true, Ordering::Release);
                    }
                    if tx.send(action).await.is_err() {
                        return;
                    }
                }
                Ok(None) => {}
                Err(_) => tracing::debug!("the {name} did not come in {LIMITS_READ_TIMEOUT:?}"),
            }
        }
    })
}

/// Forwards `events` to the UI without awaiting HTTP calls inline, while
/// session-scoped single-flight coalescing tasks handle:
/// 1. limits polling on `first` / `every`,
/// 2. plugins/tools rereads (woken on `PluginUpdated` or by limits ticks while unknown,
///    and while a plugin's status is unread),
///    which also read the status of each plugin the events named, so a change
///    of its resources' fields shows whichever client made it,
/// 3. secrets rereads (woken on `SecretsUpdated` or by limits ticks while unknown),
/// 4. sign-ins rereads (woken on `SignInsUpdated` or by limits ticks while unknown),
/// 5. programs rereads (woken on `ProgramsUpdated` or by limits ticks while unknown).
///
/// All five tasks cancel and join when `forward` ends.
#[allow(clippy::too_many_arguments)]
async fn forward<R, Fut, P, PFut, S, SFut, G, GFut, Q, QFut>(
    mut events: impl Stream<Item = Result<Event, EventStreamError>> + Unpin,
    first: Duration,
    every: Duration,
    mut read: R,
    plugins_known: bool,
    mut reread: P,
    secrets: OverviewRead<S>,
    sign_ins: OverviewRead<G>,
    programs: OverviewRead<Q>,
    tx: &mpsc::Sender<Action>,
) -> Result<(), Exit>
where
    R: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = Result<LimitsStatus, ClientError>> + Send + 'static,
    P: FnMut(bool, Vec<String>) -> PFut + Send + 'static,
    PFut: Future<Output = Reread> + Send + 'static,
    S: FnMut() -> SFut + Send + 'static,
    SFut: Future<Output = Option<Action>> + Send + 'static,
    G: FnMut() -> GFut + Send + 'static,
    GFut: Future<Output = Option<Action>> + Send + 'static,
    Q: FnMut() -> QFut + Send + 'static,
    QFut: Future<Output = Option<Action>> + Send + 'static,
{
    let shortest = Duration::from_millis(1);
    let (first, every) = (first.max(shortest), every.max(shortest));
    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);

    let plugins_known_flag = Arc::new(AtomicBool::new(plugins_known));
    let secrets_wake = Wake::new(Arc::clone(&secrets.known));
    let sign_ins_wake = Wake::new(Arc::clone(&sign_ins.known));
    let programs_wake = Wake::new(Arc::clone(&programs.known));

    let limits_dirty = Arc::new(AtomicBool::new(false));
    let limits_notify = Arc::new(Notify::new());
    let plugins_dirty = Arc::new(AtomicBool::new(false));
    let plugins_notify = Arc::new(Notify::new());
    // The plugins the `plugin_updated` events named since the last read began,
    // and those whose status a read could not get, filled before the task is
    // woken.
    let plugins_named: Arc<Mutex<BTreeSet<String>>> = Arc::new(Mutex::new(BTreeSet::new()));

    // 1. Limits ticker + single-flight limits reader.
    let limits_task = tokio::spawn({
        let tx = tx.clone();
        let mut cancel = cancel_rx.clone();
        let limits_dirty = Arc::clone(&limits_dirty);
        let limits_notify = Arc::clone(&limits_notify);
        let plugins_known_flag = Arc::clone(&plugins_known_flag);
        let plugins_dirty = Arc::clone(&plugins_dirty);
        let plugins_notify = Arc::clone(&plugins_notify);
        let plugins_named = Arc::clone(&plugins_named);
        let secrets_wake = secrets_wake.clone();
        let sign_ins_wake = sign_ins_wake.clone();
        let programs_wake = programs_wake.clone();
        async move {
            let mut ticks = tokio::time::interval_at(Instant::now() + first, every);
            ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                if !limits_dirty.swap(false, Ordering::AcqRel) {
                    tokio::select! {
                        _ = ticks.tick() => {
                            limits_dirty.store(true, Ordering::Release);
                        }
                        () = limits_notify.notified() => {}
                        () = wait_cancel(&mut cancel) => return,
                    }
                    continue;
                }
                let res = tokio::select! {
                    r = tokio::time::timeout(LIMITS_READ_TIMEOUT, read()) => r,
                    () = wait_cancel(&mut cancel) => return,
                };
                match res {
                    Ok(Ok(status)) => {
                        if tx.send(Action::LimitsLoaded(status)).await.is_err() {
                            return;
                        }
                    }
                    Ok(Err(e)) => tracing::debug!(
                        "cannot read the limits status: {}",
                        logged_client_error(&e)
                    ),
                    Err(_) => {
                        tracing::debug!("the limits status did not come in {LIMITS_READ_TIMEOUT:?}")
                    }
                }
                // Wakes the plugins read while they are unknown, and for a
                // plugin whose status an earlier read could not get: nothing
                // else would read it before the next event.
                if !plugins_known_flag.load(Ordering::Acquire) || !lock(&plugins_named).is_empty() {
                    plugins_dirty.store(true, Ordering::Release);
                    plugins_notify.notify_one();
                }
                secrets_wake.mark_if_unknown();
                sign_ins_wake.mark_if_unknown();
                programs_wake.mark_if_unknown();
            }
        }
    });

    // 2. Single-flight coalescing plugins/tools reread task.
    let plugins_task = tokio::spawn({
        let tx = tx.clone();
        let mut cancel = cancel_rx.clone();
        let dirty = Arc::clone(&plugins_dirty);
        let notify = Arc::clone(&plugins_notify);
        let known_flag = Arc::clone(&plugins_known_flag);
        let named_set = Arc::clone(&plugins_named);
        async move {
            loop {
                if !dirty.swap(false, Ordering::AcqRel) {
                    tokio::select! {
                        () = notify.notified() => {}
                        () = wait_cancel(&mut cancel) => return,
                    }
                    continue;
                }
                let known = known_flag.load(Ordering::Acquire);
                // Each read names a plugin once; one named while it is out is
                // read by the next.
                let named: Vec<String> =
                    std::mem::take(&mut *lock(&named_set)).into_iter().collect();
                // No limit of its own: each read inside is bounded, and a slow
                // status must not drop the tools.
                let done = tokio::select! {
                    r = reread(known, named) => r,
                    () = wait_cancel(&mut cancel) => return,
                };
                for action in done.actions {
                    if matches!(action, Action::PluginsLoaded { .. }) {
                        known_flag.store(true, Ordering::Release);
                    }
                    if tx.send(action).await.is_err() {
                        return;
                    }
                }
                // Read with the next event's, or at the next limits tick.
                lock(&named_set).extend(done.unread);
            }
        }
    });

    // 3., 4. and 5. Single-flight coalescing secrets, sign-ins and programs
    // reread tasks.
    let secrets_task = spawn_overview_reread(
        "secrets overview",
        secrets.reread,
        secrets_wake.clone(),
        tx.clone(),
        cancel_rx.clone(),
        |action| matches!(action, Action::SecretsLoaded(_)),
    );
    let sign_ins_task = spawn_overview_reread(
        "sign-ins overview",
        sign_ins.reread,
        sign_ins_wake.clone(),
        tx.clone(),
        cancel_rx.clone(),
        |action| matches!(action, Action::SignInsLoaded(_)),
    );
    let programs_task = spawn_overview_reread(
        "programs status",
        programs.reread,
        programs_wake.clone(),
        tx.clone(),
        cancel_rx,
        |action| matches!(action, Action::ProgramsLoaded(_)),
    );

    let result = loop {
        match events.next().await {
            Some(Ok(event)) => {
                let plugin = match &event.kind {
                    EventKind::PluginUpdated(status) => Some(status.id.clone()),
                    _ => None,
                };
                let secrets_event = matches!(event.kind, EventKind::SecretsUpdated {});
                let sign_ins_event = matches!(event.kind, EventKind::SignInsUpdated {});
                let programs_event = matches!(event.kind, EventKind::ProgramsUpdated {});
                if let Err(e) = send(tx, Action::Event(event)).await {
                    break Err(e);
                }
                if let Some(id) = plugin {
                    lock(&plugins_named).insert(id);
                    plugins_dirty.store(true, Ordering::Release);
                    plugins_notify.notify_one();
                }
                if secrets_event {
                    secrets_wake.mark();
                }
                if sign_ins_event {
                    sign_ins_wake.mark();
                }
                if programs_event {
                    programs_wake.mark();
                }
            }
            Some(Err(err)) => {
                log_stream_error(&err);
                break Ok(());
            }
            None => break Ok(()),
        }
    };
    let _ = cancel_tx.send(true);
    let _ = tokio::join!(
        limits_task,
        plugins_task,
        secrets_task,
        sign_ins_task,
        programs_task
    );
    result
}

async fn send(tx: &mpsc::Sender<Action>, action: Action) -> Result<(), Exit> {
    tx.send(action).await.map_err(|_| Exit::ReceiverGone)
}

#[cfg(test)]
mod tests {
    use smithagents_core::program::ProgramsStatus;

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
            Action::PluginFieldsRead(statuses) => {
                let ids: Vec<&str> = statuses.iter().map(|s| s.id.as_str()).collect();
                format!("fields {}", ids.join(","))
            }
            Action::PluginsLoaded { plugins, tools } => {
                format!("plugins {}, tools {}", plugins.len(), tools.len())
            }
            Action::SecretsLoaded(_) => "secrets".to_owned(),
            Action::SignInsLoaded(_) => "sign-ins".to_owned(),
            Action::ProgramsLoaded(_) => "programs".to_owned(),
            Action::ProgramsUnknown => "programs unknown".to_owned(),
            other => panic!("forward sent {other:?}"),
        }
    }

    #[tokio::test]
    async fn the_status_is_read_again_one_read_at_a_time_and_a_failure_changes_nothing() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let (events_tx, events) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
        let (tx, mut rx) = mpsc::channel(16);
        let calls = Arc::new(AtomicUsize::new(0));
        let read = {
            let calls = calls.clone();
            let publisher = Arc::new(Mutex::new(Some(events_tx.clone())));
            move || {
                let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                let (calls, publisher) = (calls.clone(), publisher.clone());
                async move {
                    match n {
                        1 => {
                            if let Some(p) = publisher.lock().unwrap().take() {
                                p.unbounded_send(Ok(event(1))).unwrap();
                            }
                            tokio::time::sleep(Duration::from_millis(30)).await;
                            assert_eq!(calls.load(Ordering::SeqCst), 1, "two reads at once");
                            Ok(status(1.0))
                        }
                        2 => Err(ClientError::Api {
                            status: 500,
                            code: "internal".into(),
                            message: "the store failed".into(),
                        }),
                        3 => std::future::pending().await,
                        n => Ok(status(n as f64)),
                    }
                }
            }
        };
        let first = Duration::from_millis(200);
        let every = Duration::from_millis(10);
        let start = Instant::now();
        let mut publisher = Some(events_tx);
        let ui = async {
            let mut seen: Vec<String> = Vec::new();
            while !(seen.iter().any(|s| s == "event 1") && seen.iter().any(|s| s == "status 4")) {
                let action = short(&rx.recv().await.expect("the link goes on"));
                if seen.is_empty() {
                    assert!(
                        start.elapsed() >= first,
                        "the first action came after {:?}",
                        start.elapsed()
                    );
                }
                if action == "status 4" {
                    assert!(
                        start.elapsed() >= LIMITS_READ_TIMEOUT,
                        "{:?}",
                        start.elapsed()
                    );
                }
                seen.push(action);
            }
            let publisher = publisher.take().unwrap();
            publisher.unbounded_send(Ok(event(2))).unwrap();
            drop(publisher);
            loop {
                let action = short(&rx.recv().await.expect("the link goes on"));
                if action == "event 2" {
                    break;
                }
            }
            seen
        };
        let both = async {
            tokio::join!(
                forward(
                    events,
                    first,
                    every,
                    read,
                    true,
                    |_, _| async { Reread::default() },
                    no_overview(),
                    no_overview(),
                    no_overview(),
                    &tx,
                ),
                ui
            )
        };
        let (forwarded, seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the UI saw the actions it waits for");
        // Non-blocking: `event 1` is forwarded immediately while read #1 sleeps.
        assert!(seen.contains(&"event 1".to_owned()), "{seen:?}");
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
        let refused = ClientError::Connect("connection refused".to_owned());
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

        let (tx, mut rx) = mpsc::channel(16);
        let (events_tx, events) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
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
                    |_, _| async { Reread::default() },
                    no_overview(),
                    no_overview(),
                    no_overview(),
                    &tx,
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

        let (tx, mut rx) = mpsc::channel(16);
        let connect = send_limits_at_connect(&tx, Ok(status(1.0))).await;
        assert!(connect.is_ok());
        assert_eq!(short(&rx.try_recv().unwrap()), "status 1");
        assert!(rx.try_recv().is_err(), "nothing else is sent");
    }

    fn github() -> smithagents_core::plugin::PluginStatus {
        serde_json::from_value(serde_json::json!({
            "id": "github", "name": "GitHub", "version": "0.1.0", "host": "dylib",
            "builtin": true, "enabled": true, "state": {"kind": "ready"},
            "hosts": [], "secrets": [], "settings": [], "resources": []
        }))
        .unwrap()
    }

    fn plugin_event(seq: u64) -> Event {
        plugin_event_of(seq, "github")
    }

    /// A `plugin_updated` event of the plugin `id`.
    fn plugin_event_of(seq: u64, id: &str) -> Event {
        let mut status = github();
        status.id = id.to_owned();
        Event {
            seq,
            at: "2026-11-29T10:00:00Z".parse().unwrap(),
            kind: smithagents_core::event::EventKind::PluginUpdated(status),
        }
    }

    /// The fields read of the plugins `named`: each status is `github`'s, its
    /// `id` set to the name.
    fn fields_of(named: &[String]) -> Action {
        Action::PluginFieldsRead(
            named
                .iter()
                .map(|id| {
                    let mut status = github();
                    status.id = id.clone();
                    status
                })
                .collect(),
        )
    }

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

    /// Streams `events` one by one with a brief yield between plugin/secrets
    /// triggers so background coalescing tasks can process, keeping the stream
    /// open until `expected_calls` (if set) or `expected_actions` have arrived.
    async fn forwarded_with_triggers<P, PFut, S, SFut>(
        events: Vec<Event>,
        known: bool,
        reread: P,
        reread_secrets: S,
        wait_actions: usize,
    ) -> Vec<Action>
    where
        P: FnMut(bool, Vec<String>) -> PFut + Send + 'static,
        PFut: Future<Output = Reread> + Send + 'static,
        S: FnMut() -> SFut + Send + 'static,
        SFut: Future<Output = Option<Action>> + Send + 'static,
    {
        forwarded_with_overviews(
            events,
            known,
            reread,
            OverviewRead::new(reread_secrets, true),
            no_overview(),
            no_overview(),
            wait_actions,
        )
        .await
    }

    /// An overview that is known and whose reread answers nothing: the
    /// tests that do not look at it never see an action of it.
    fn no_overview() -> OverviewRead<impl FnMut() -> std::future::Ready<Option<Action>> + Send> {
        OverviewRead::new(|| std::future::ready(None), true)
    }

    /// [`forwarded_with_triggers`] with the three overviews' rereads given.
    async fn forwarded_with_overviews<P, PFut, S, SFut, G, GFut, Q, QFut>(
        events: Vec<Event>,
        known: bool,
        reread: P,
        secrets: OverviewRead<S>,
        sign_ins: OverviewRead<G>,
        programs: OverviewRead<Q>,
        wait_actions: usize,
    ) -> Vec<Action>
    where
        P: FnMut(bool, Vec<String>) -> PFut + Send + 'static,
        PFut: Future<Output = Reread> + Send + 'static,
        S: FnMut() -> SFut + Send + 'static,
        SFut: Future<Output = Option<Action>> + Send + 'static,
        G: FnMut() -> GFut + Send + 'static,
        GFut: Future<Output = Option<Action>> + Send + 'static,
        Q: FnMut() -> QFut + Send + 'static,
        QFut: Future<Output = Option<Action>> + Send + 'static,
    {
        let overviews = (secrets, sign_ins, programs);
        let hour = Duration::from_secs(3600);
        forwarded_paced(events, known, reread, overviews, None, hour, wait_actions).await
    }

    /// Streams `events` like [`forwarded_with_overviews`]. With a `gate`, the
    /// second event and each later one wait for the gate to be opened (once
    /// each), so a test orders them by what the reread has done and not by
    /// the time between them.
    async fn forwarded_paced<P, PFut, S, SFut, G, GFut, Q, QFut>(
        events: Vec<Event>,
        known: bool,
        reread: P,
        overviews: (OverviewRead<S>, OverviewRead<G>, OverviewRead<Q>),
        gate: Option<Arc<Notify>>,
        tick: Duration,
        wait_actions: usize,
    ) -> Vec<Action>
    where
        P: FnMut(bool, Vec<String>) -> PFut + Send + 'static,
        PFut: Future<Output = Reread> + Send + 'static,
        S: FnMut() -> SFut + Send + 'static,
        SFut: Future<Output = Option<Action>> + Send + 'static,
        G: FnMut() -> GFut + Send + 'static,
        GFut: Future<Output = Option<Action>> + Send + 'static,
        Q: FnMut() -> QFut + Send + 'static,
        QFut: Future<Output = Option<Action>> + Send + 'static,
    {
        let (secrets, sign_ins, programs) = overviews;
        let (tx, mut rx) = mpsc::channel(32);
        let (events_tx, events_rx) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
        let read = || async { Ok(status(1.0)) };
        let producer = async move {
            for (n, ev) in events.into_iter().enumerate() {
                if let (Some(gate), true) = (&gate, n > 0) {
                    gate.notified().await;
                }
                events_tx.unbounded_send(Ok(ev)).unwrap();
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            // Hold stream open until expected actions are collected by consumer.
            events_tx
        };
        let ui = async {
            let holder = producer.await;
            let mut seen = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(5);
            while seen.len() < wait_actions {
                let left = deadline.saturating_duration_since(Instant::now());
                match tokio::time::timeout(left, rx.recv()).await {
                    Ok(Some(action)) => seen.push(action),
                    _ => break,
                }
            }
            drop(holder);
            while let Ok(action) = rx.try_recv() {
                seen.push(action);
            }
            seen
        };
        let both = async {
            tokio::join!(
                forward(
                    events_rx, tick, tick, read, known, reread, secrets, sign_ins, programs, &tx,
                ),
                ui
            )
        };
        let (forwarded, seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the forwarding ends with the stream");
        assert!(matches!(forwarded, Ok(())));
        seen
    }

    /// What each call of a reread was given: whether the plugins were known
    /// and the plugins the events named.
    type RereadCalls = Arc<Mutex<Vec<(bool, Vec<String>)>>>;

    /// A reread that records each call and answers `answer(n, named)`, `n`
    /// counting the calls from 1.
    fn recording_reread(
        calls: &RereadCalls,
        answer: impl Fn(usize, &[String]) -> Reread + Send + Sync + 'static,
    ) -> impl FnMut(bool, Vec<String>) -> std::future::Ready<Reread> + Send + 'static {
        let calls = calls.clone();
        let answer = Arc::new(answer);
        move |known, named| {
            let mut guard = calls.lock().unwrap();
            let reply = {
                let n = guard.len() + 1;
                answer(n, &named)
            };
            guard.push((known, named));
            std::future::ready(reply)
        }
    }

    /// Actions to send and no plugin left unread.
    fn reread_of(actions: Vec<Action>) -> Reread {
        Reread {
            actions,
            unread: Vec::new(),
        }
    }

    #[tokio::test]
    async fn a_plugin_event_is_followed_by_a_fresh_read_of_the_tools() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |n, _| {
            reread_of(if n == 1 {
                vec![Action::ToolsLoaded(vec![issues_tool()])]
            } else {
                Vec::new()
            })
        });
        let events = vec![plugin_event(1), event(2), plugin_event(3)];
        let seen: Vec<String> = forwarded_with_triggers(events, true, reread, || async { None }, 4)
            .await
            .iter()
            .map(short)
            .collect();
        assert_eq!(seen, ["event 1", "tools 1", "event 2", "event 3"]);
        let github = vec!["github".to_owned()];
        assert_eq!(
            *calls.lock().unwrap(),
            [(true, github.clone()), (true, github)],
            "one read per plugin event, naming its plugin"
        );
    }

    #[tokio::test]
    async fn each_plugin_an_event_names_is_read_again_with_the_tools() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |_, named: &[String]| Reread {
            actions: vec![Action::ToolsLoaded(vec![issues_tool()]), fields_of(named)],
            unread: Vec::new(),
        });
        let events = vec![
            plugin_event_of(1, "github"),
            event(2),
            plugin_event_of(3, "notes"),
            plugin_event_of(4, "github"),
        ];
        let seen: Vec<String> = forwarded_with_triggers(events, true, reread, || async { None }, 6)
            .await
            .iter()
            .map(short)
            .collect();
        assert!(seen.iter().any(|s| s.starts_with("fields ")), "{seen:?}");
        let calls = calls.lock().unwrap();
        assert!(calls.iter().all(|(known, _)| *known));
        let named: Vec<&String> = calls.iter().flat_map(|(_, n)| n).collect();
        for id in ["github", "notes"] {
            assert!(named.iter().any(|n| *n == id), "{id} is read: {calls:?}");
        }
        assert!(
            calls.iter().all(|(_, n)| n.windows(2).all(|w| w[0] < w[1])),
            "each read names a plugin once"
        );
    }

    #[tokio::test]
    async fn a_plugin_whose_status_did_not_come_is_read_with_the_next_event() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        // The second event is sent once the first read has begun, so the two
        // can never be one read whatever the time between them.
        let gate = Arc::new(Notify::new());
        let opens = gate.clone();
        let reread = recording_reread(&calls, move |n, _| {
            if n == 1 {
                opens.notify_one();
            }
            Reread {
                actions: Vec::new(),
                // The first read could not read `notes`.
                unread: if n == 1 {
                    vec!["notes".to_owned()]
                } else {
                    Vec::new()
                },
            }
        });
        let events = vec![plugin_event_of(1, "notes"), plugin_event_of(2, "github")];
        let overviews = (
            OverviewRead::new(|| async { None }, true),
            no_overview(),
            no_overview(),
        );
        let hour = Duration::from_secs(3600);
        forwarded_paced(events, true, reread, overviews, Some(gate), hour, 2).await;
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2, "one read per event: {calls:?}");
        assert_eq!(calls[0].1, ["notes"]);
        assert_eq!(
            calls[1].1,
            ["github", "notes"],
            "the plugin left unread is named again, once, in order"
        );
    }

    #[tokio::test]
    async fn a_plugin_whose_status_did_not_come_is_read_again_at_the_next_limits_tick() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |n, _| Reread {
            // The first read could not read `notes`; the second can.
            actions: if n == 1 {
                Vec::new()
            } else {
                vec![Action::ToolsLoaded(vec![issues_tool()])]
            },
            unread: if n == 1 {
                vec!["notes".to_owned()]
            } else {
                Vec::new()
            },
        });
        let overviews = (
            OverviewRead::new(|| async { None }, true),
            no_overview(),
            no_overview(),
        );
        // One event, and no other: only a tick can wake the read again. Each
        // tick brings a limits status too, so the test waits for several.
        let seen: Vec<String> = forwarded_paced(
            vec![plugin_event_of(1, "notes")],
            true,
            reread,
            overviews,
            None,
            Duration::from_millis(20),
            6,
        )
        .await
        .iter()
        .map(short)
        .collect();
        assert!(
            seen.iter().any(|s| s == "tools 1"),
            "the second read ran: {seen:?}"
        );
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2, "one read more, not one per tick: {calls:?}");
        assert_eq!(calls[1].1, ["notes"], "the plugin left unread");
    }

    #[tokio::test]
    async fn a_status_that_never_comes_is_read_at_every_limits_tick_one_read_at_a_time() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |_, _| Reread {
            actions: Vec::new(),
            unread: vec!["notes".to_owned()],
        });
        let overviews = (
            OverviewRead::new(|| async { None }, true),
            no_overview(),
            no_overview(),
        );
        forwarded_paced(
            vec![plugin_event_of(1, "notes")],
            true,
            reread,
            overviews,
            None,
            Duration::from_millis(20),
            10,
        )
        .await;
        let calls = calls.lock().unwrap();
        assert!(
            calls.len() >= 3,
            "read again at each tick, not once: {} reads",
            calls.len()
        );
        assert!(
            calls
                .iter()
                .all(|(known, named)| *known && named == &["notes"]),
            "each read names the plugin once, and no other: {calls:?}"
        );
    }

    #[tokio::test]
    async fn while_the_plugins_are_unknown_a_reread_asks_for_them_too() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |n, _| {
            reread_of(if n == 1 {
                vec![Action::PluginsLoaded {
                    plugins: Vec::new(),
                    tools: vec![issues_tool()],
                }]
            } else {
                Vec::new()
            })
        });
        let seen: Vec<String> = forwarded_with_triggers(
            vec![plugin_event(1), plugin_event(2)],
            false,
            reread,
            || async { None },
            3,
        )
        .await
        .iter()
        .map(short)
        .collect();
        assert_eq!(seen, ["event 1", "plugins 0, tools 1", "event 2"]);
        assert_eq!(known_of(&calls), [false, true], "known from the load on");

        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |_, _| reread_of(Vec::new()));
        let seen: Vec<String> = forwarded_with_triggers(
            vec![plugin_event(1), plugin_event(2)],
            false,
            reread,
            || async { None },
            2,
        )
        .await
        .iter()
        .map(short)
        .collect();
        assert_eq!(seen, ["event 1", "event 2"]);
        assert_eq!(known_of(&calls), [false, false]);
    }

    /// Whether the plugins were known at each call of a reread.
    fn known_of(calls: &RereadCalls) -> Vec<bool> {
        calls
            .lock()
            .unwrap()
            .iter()
            .map(|(known, _)| *known)
            .collect()
    }

    #[tokio::test]
    async fn plugins_left_unknown_at_connect_are_read_again_with_the_status() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |_, _| {
            reread_of(vec![Action::PluginsLoaded {
                plugins: Vec::new(),
                tools: vec![issues_tool()],
            }])
        });
        let (tx, mut rx) = mpsc::channel(16);
        let (events_tx, events) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
        let read = || async { Ok(status(1.0)) };
        let ui = async {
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
                    no_overview(),
                    no_overview(),
                    no_overview(),
                    &tx,
                ),
                ui
            )
        };
        let (forwarded, seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the ticks sent the status and the plugins");
        assert!(seen.contains(&"plugins 0, tools 1".to_owned()), "{seen:?}");
        assert!(seen.contains(&"status 1".to_owned()), "{seen:?}");
        assert_eq!(
            *calls.lock().unwrap(),
            [(false, Vec::<String>::new())],
            "one read, while unknown, of no plugin an event named"
        );
        assert!(matches!(forwarded, Ok(())));
    }

    #[tokio::test]
    async fn forward_drains_ws_events_immediately_while_slow_rereads_are_in_flight() {
        use crate::model::ShellModel;

        let (events_tx, events) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
        let (tx, mut rx) = mpsc::channel(16);
        let reread = |_, _| std::future::pending::<Reread>();
        let read = || std::future::pending::<Result<LimitsStatus, ClientError>>();

        let start = Instant::now();
        let every = Duration::from_millis(5);
        let ui = async {
            events_tx.unbounded_send(Ok(plugin_event(1))).unwrap();
            events_tx.unbounded_send(Ok(event(2))).unwrap();
            let first = short(&rx.recv().await.unwrap());
            let second = short(&rx.recv().await.unwrap());
            assert_eq!((first.as_str(), second.as_str()), ("event 1", "event 2"));
            assert!(
                start.elapsed() < Duration::from_millis(500),
                "events stalled behind slow HTTP rereads: {:?}",
                start.elapsed()
            );
            drop(events_tx);
        };
        let both = async {
            tokio::join!(
                forward(
                    events,
                    every,
                    every,
                    read,
                    true,
                    reread,
                    no_overview(),
                    no_overview(),
                    no_overview(),
                    &tx,
                ),
                ui
            )
        };
        let (forwarded, ()) = tokio::time::timeout(Duration::from_secs(2), both)
            .await
            .expect("forward must cancel hung tasks and exit promptly");
        assert!(matches!(forwarded, Ok(())));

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
        assert_eq!(model.plugins().tools(), [issues_tool()]);
    }

    fn secrets_event(seq: u64) -> Event {
        Event {
            seq,
            at: "2026-11-29T10:00:00Z".parse().unwrap(),
            kind: EventKind::SecretsUpdated {},
        }
    }

    fn empty_overview() -> smithagents_core::secrets::SecretsOverview {
        serde_json::from_value(serde_json::json!({
            "file": {"state": "missing", "message": null},
            "providers": [], "plugins": [], "agent_env": [], "unused": []
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn a_secrets_event_is_followed_by_the_overview_the_reread_answers() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                std::future::ready((n == 1).then(|| Action::SecretsLoaded(empty_overview())))
            }
        };
        let events = vec![secrets_event(1), event(2), secrets_event(3)];
        let sent = forwarded_with_triggers(
            events,
            true,
            |_, _| async { Reread::default() },
            reread_secrets,
            4,
        )
        .await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert_eq!(seen, ["event 1", "secrets", "event 2", "event 3"]);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "one read per secrets event"
        );
    }

    async fn ticked<S, SFut>(
        statuses: usize,
        secrets_known: bool,
        reread_secrets: S,
    ) -> (Vec<Action>, usize)
    where
        S: FnMut() -> SFut + Send + 'static,
        SFut: Future<Output = Option<Action>> + Send + 'static,
    {
        ticked_overviews(
            statuses,
            OverviewRead::new(reread_secrets, secrets_known),
            no_overview(),
            no_overview(),
        )
        .await
    }

    /// [`ticked`] with the three overviews' rereads given.
    async fn ticked_overviews<S, SFut, G, GFut, Q, QFut>(
        statuses: usize,
        secrets: OverviewRead<S>,
        sign_ins: OverviewRead<G>,
        programs: OverviewRead<Q>,
    ) -> (Vec<Action>, usize)
    where
        S: FnMut() -> SFut + Send + 'static,
        SFut: Future<Output = Option<Action>> + Send + 'static,
        G: FnMut() -> GFut + Send + 'static,
        GFut: Future<Output = Option<Action>> + Send + 'static,
        Q: FnMut() -> QFut + Send + 'static,
        QFut: Future<Output = Option<Action>> + Send + 'static,
    {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let reads = Arc::new(AtomicUsize::new(0));
        let read = {
            let reads = reads.clone();
            move || {
                reads.fetch_add(1, Ordering::SeqCst);
                async { Ok(status(1.0)) }
            }
        };
        let (tx, mut rx) = mpsc::channel(16);
        let (events_tx, events) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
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
                    |_, _| async { Reread::default() },
                    secrets,
                    sign_ins,
                    programs,
                    &tx,
                ),
                ui
            )
        };
        let (forwarded, mut seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the ticks sent the statuses");
        assert!(matches!(forwarded, Ok(())));
        while let Ok(action) = rx.try_recv() {
            seen.push(action);
        }
        (seen, reads.load(Ordering::SeqCst))
    }

    #[tokio::test]
    async fn an_overview_the_connect_could_not_read_is_read_again_with_the_status() {
        use crate::model::ShellModel;
        use std::sync::atomic::{AtomicUsize, Ordering};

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

        let calls = Arc::new(AtomicUsize::new(0));
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Some(Action::SecretsLoaded(empty_overview())))
            }
        };
        let (sent, _) = ticked(4, known, reread_secrets).await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.contains(&"secrets".to_owned()), "{seen:?}");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "read again once: {seen:?}");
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

        let calls = Arc::new(AtomicUsize::new(0));
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        let (sent, reads) = ticked(3, false, reread_secrets).await;
        assert!(reads >= 3, "{reads}");
        assert!(
            calls.load(Ordering::SeqCst) >= 1,
            "overview read while unknown"
        );
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.iter().all(|action| action == "status 1"), "{seen:?}");

        let calls = Arc::new(AtomicUsize::new(0));
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked(3, true, reread_secrets).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    fn sign_ins_event(seq: u64) -> Event {
        Event {
            seq,
            at: "2026-12-07T10:00:00Z".parse().unwrap(),
            kind: EventKind::SignInsUpdated {},
        }
    }

    fn empty_sign_ins() -> smithagents_core::sign_ins::SignInsOverview {
        smithagents_core::sign_ins::SignInsOverview {
            interval_mins: Some(15),
            sign_ins: Vec::new(),
        }
    }

    /// A reread of the sign-ins that takes a moment, so events that come
    /// meanwhile find it running, and counts its calls.
    fn slow_sign_ins_reread(
        calls: &Arc<std::sync::atomic::AtomicUsize>,
    ) -> impl FnMut() -> futures::future::BoxFuture<'static, Option<Action>> + Send + 'static {
        use std::sync::atomic::Ordering;

        let calls = calls.clone();
        move || {
            calls.fetch_add(1, Ordering::SeqCst);
            async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                Some(Action::SignInsLoaded(empty_sign_ins()))
            }
            .boxed()
        }
    }

    #[tokio::test]
    async fn a_sign_ins_event_reads_the_overview_again_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        // Three events in a row, the reread slower than all of them: the
        // reads run one at a time and the events that come meanwhile are
        // one more read, never three.
        let events = vec![sign_ins_event(1), sign_ins_event(2), sign_ins_event(3)];
        let sent = forwarded_with_overviews(
            events,
            true,
            |_, _| async { Reread::default() },
            no_overview(),
            OverviewRead::new(slow_sign_ins_reread(&calls), true),
            no_overview(),
            4,
        )
        .await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert_eq!(seen[..3], ["event 1", "event 2", "event 3"], "{seen:?}");
        assert_eq!(seen[3], "sign-ins", "{seen:?}");
        let reads = calls.load(Ordering::SeqCst);
        assert!(
            (1..=2).contains(&reads),
            "{reads} reads for three events in a row"
        );
    }

    #[tokio::test]
    async fn while_the_sign_ins_are_unknown_a_limits_tick_reads_them_again() {
        use crate::model::ShellModel;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let unknown = Duration::from_millis(20);
        let at_connect = sign_ins::overview_at_connect(unknown, std::future::pending()).await;
        assert_eq!(at_connect, Action::SignInsUnknown);
        let known = matches!(at_connect, Action::SignInsLoaded(_));
        assert!(!known);

        let calls = Arc::new(AtomicUsize::new(0));
        let reread = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Some(Action::SignInsLoaded(empty_sign_ins())))
            }
        };
        let (sent, _) = ticked_overviews(
            4,
            no_overview(),
            OverviewRead::new(reread, known),
            no_overview(),
        )
        .await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.contains(&"sign-ins".to_owned()), "{seen:?}");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "read again once, then known: {seen:?}"
        );
        let mut model = ShellModel::new();
        model.apply(at_connect);
        assert_eq!(model.sign_ins(), None);
        for action in sent {
            model.apply(action);
        }
        assert_eq!(model.sign_ins(), Some(&empty_sign_ins()));

        // A read that answers nothing leaves it unknown: every tick asks.
        let calls = Arc::new(AtomicUsize::new(0));
        let silent = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        let (sent, reads) = ticked_overviews(
            3,
            no_overview(),
            OverviewRead::new(silent, false),
            no_overview(),
        )
        .await;
        assert!(reads >= 3, "{reads}");
        assert!(calls.load(Ordering::SeqCst) >= 1, "read while unknown");
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.iter().all(|action| action == "status 1"), "{seen:?}");

        // Known: the ticks never ask.
        let calls = Arc::new(AtomicUsize::new(0));
        let unasked = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked_overviews(
            3,
            no_overview(),
            OverviewRead::new(unasked, true),
            no_overview(),
        )
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn an_overview_an_edit_read_is_known_to_the_ticks() {
        use std::sync::atomic::AtomicUsize;

        // The connect's read failed: the overview starts unknown.
        let known = Arc::new(AtomicBool::new(false));
        // An edit's read succeeds and sends the overview.
        let (tx, mut rx) = mpsc::channel(4);
        sign_ins::send_read(
            &tx,
            Duration::from_secs(10),
            "sign-ins overview",
            async { Ok(empty_sign_ins()) },
            Action::SignInsLoaded,
            &known,
        )
        .await;
        assert_eq!(
            rx.try_recv().ok(),
            Some(Action::SignInsLoaded(empty_sign_ins()))
        );
        // The next limits ticks read nothing.
        let calls = Arc::new(AtomicUsize::new(0));
        let unasked = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked_overviews(
            3,
            no_overview(),
            OverviewRead::shared(unasked, Arc::clone(&known)),
            no_overview(),
        )
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 0, "reread a known overview");
    }

    fn programs_event(seq: u64) -> Event {
        Event {
            seq,
            at: "2026-12-08T10:00:00Z".parse().unwrap(),
            kind: EventKind::ProgramsUpdated {},
        }
    }

    fn empty_programs() -> ProgramsStatus {
        serde_json::from_value(serde_json::json!({
            "programs": [],
            "git": {"state": "ok", "path": null, "version": null, "message": null, "checked_at": null}
        }))
        .unwrap()
    }

    /// [`slow_sign_ins_reread`]'s twin for the programs status: a moment
    /// long, counting its calls.
    fn slow_programs_reread(
        calls: &Arc<std::sync::atomic::AtomicUsize>,
    ) -> impl FnMut() -> futures::future::BoxFuture<'static, Option<Action>> + Send + 'static {
        use std::sync::atomic::Ordering;

        let calls = calls.clone();
        move || {
            calls.fetch_add(1, Ordering::SeqCst);
            async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                Some(Action::ProgramsLoaded(empty_programs()))
            }
            .boxed()
        }
    }

    #[tokio::test]
    async fn a_programs_event_reads_the_status_again_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let events = vec![programs_event(1), programs_event(2), programs_event(3)];
        let sent = forwarded_with_overviews(
            events,
            true,
            |_, _| async { Reread::default() },
            no_overview(),
            no_overview(),
            OverviewRead::new(slow_programs_reread(&calls), true),
            4,
        )
        .await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert_eq!(seen[..3], ["event 1", "event 2", "event 3"], "{seen:?}");
        assert_eq!(seen[3], "programs", "{seen:?}");
        let reads = calls.load(Ordering::SeqCst);
        assert!(
            (1..=2).contains(&reads),
            "{reads} reads for three events in a row"
        );
    }

    #[tokio::test]
    async fn while_the_programs_are_unknown_a_limits_tick_reads_them_again() {
        use crate::model::ShellModel;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let at_connect =
            programs::status_at_connect(Duration::from_millis(20), std::future::pending()).await;
        assert_eq!(at_connect, Action::ProgramsUnknown);
        let calls = Arc::new(AtomicUsize::new(0));
        let reread = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Some(Action::ProgramsLoaded(empty_programs())))
            }
        };
        let (sent, _) = ticked_overviews(
            4,
            no_overview(),
            no_overview(),
            OverviewRead::new(reread, false),
        )
        .await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.contains(&"programs".to_owned()), "{seen:?}");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "read again once, then known: {seen:?}"
        );
        let mut model = ShellModel::new();
        model.apply(at_connect);
        assert_eq!(model.programs(), None);
        for action in sent {
            model.apply(action);
        }
        assert_eq!(model.programs(), Some(&empty_programs()));
        // Known: the ticks never ask.
        let calls = Arc::new(AtomicUsize::new(0));
        let unasked = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked_overviews(
            3,
            no_overview(),
            no_overview(),
            OverviewRead::new(unasked, true),
        )
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_program_command_s_answer_is_sent_and_known_to_the_ticks() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let known = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = mpsc::channel(4);
        let answered = programs::sent_answer(&tx, &known, empty_programs()).await;
        assert_eq!(answered, empty_programs());
        assert_eq!(
            rx.try_recv().ok(),
            Some(Action::ProgramsLoaded(empty_programs()))
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let unasked = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked_overviews(
            3,
            no_overview(),
            no_overview(),
            OverviewRead::shared(unasked, Arc::clone(&known)),
        )
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    // The flag a reread ticks on is the connection's own, the one its commands
    // set too: a later change cannot hand the ticks another flag.
    #[test]
    fn a_reread_ticks_on_the_flag_the_connection_holds() {
        use smithagents_core::daemon::{DaemonInfo, DaemonToken};

        let info = DaemonInfo {
            pid: 0,
            port: 1,
            token: DaemonToken::new("a2-stand-in-token"),
            version: "0.0.0".into(),
            tls: None,
        };
        let live = Live {
            client: Client::new(&info),
            endpoint: Endpoint {
                port: 1,
                token: DaemonToken::new("a2-stand-in-token"),
            },
            lost: None,
            secrets_known: Arc::new(AtomicBool::new(false)),
            sign_ins_known: Arc::new(AtomicBool::new(false)),
            programs_known: Arc::new(AtomicBool::new(false)),
        };
        let secrets = live.secrets_read(|| std::future::ready(None::<Action>));
        let sign_ins = live.sign_ins_read(|| std::future::ready(None::<Action>));
        let programs = live.programs_read(|| std::future::ready(None::<Action>));
        assert!(Arc::ptr_eq(&secrets.known, &live.secrets_known));
        assert!(Arc::ptr_eq(&sign_ins.known, &live.sign_ins_known));
        assert!(Arc::ptr_eq(&programs.known, &live.programs_known));
        assert!(!Arc::ptr_eq(&secrets.known, &sign_ins.known));
        assert!(!Arc::ptr_eq(&programs.known, &sign_ins.known));
    }

    /// A link that is connected to `client`, with both overviews unknown.
    fn link_to(client: Client) -> DaemonLink {
        use smithagents_core::daemon::DaemonToken;

        let shared = Arc::new(Shared::default());
        let (tx, _rx) = mpsc::channel(16);
        *lock(&shared.connected) = Some(Live {
            client,
            endpoint: Endpoint {
                port: 1,
                token: DaemonToken::new("a2-stand-in-token"),
            },
            lost: None,
            secrets_known: Arc::new(AtomicBool::new(false)),
            sign_ins_known: Arc::new(AtomicBool::new(false)),
            programs_known: Arc::new(AtomicBool::new(false)),
        });
        DaemonLink {
            cmd: Commander {
                shared: Arc::clone(&shared),
                handle: Handle::current(),
                tx,
            },
            shared,
            stop: Arc::new(Notify::new()),
            thread: Mutex::new(None),
        }
    }

    /// Whether the secrets overview and the sign-ins overview are known to
    /// the ticks of `link`'s connection.
    fn known(link: &DaemonLink) -> (bool, bool) {
        (
            link.cmd.secrets_known().load(Ordering::Acquire),
            link.cmd.sign_ins_known().load(Ordering::Acquire),
        )
    }

    #[tokio::test]
    async fn each_command_store_marks_its_overview_known_only_when_it_answers() {
        use super::secrets::tests::{stand_in, Answer, NO_ROUTE, STAND_IN_VARIABLE};
        use crate::link::{SecretCommands as _, SignInCommands as _};
        use smithagents_core::secrets::PointerInput;

        const SECRETS: &str = r#"{"file": {"state": "ok", "message": null},
            "providers": [], "plugins": [], "agent_env": [], "unused": []}"#;
        const SIGN_INS: &str = r#"{"interval_mins": 15, "sign_ins": []}"#;
        let pointer = PointerInput::Env {
            name: "SMITHAGENTS_SECRET_A2_STAND_IN".into(),
        };

        // A daemon that answers every call.
        let (client, _closed, server) = stand_in(|method, path| match (method, path) {
            ("GET", "/v1/secrets") | ("POST", "/v1/secrets/check") => Answer::Now(200, SECRETS),
            ("GET", "/v1/sign-ins") => Answer::Now(200, SIGN_INS),
            ("POST", "/v1/sign-ins/check") => Answer::Now(200, "{}"),
            ("PUT", "/v1/secrets/agent-env/A2_STAND_IN") => Answer::Now(200, STAND_IN_VARIABLE),
            _ => Answer::Now(404, NO_ROUTE),
        })
        .await;
        let link = link_to(client.clone());
        assert_eq!(known(&link), (false, false));
        link.refresh_secrets().await.expect("the secrets answer");
        assert_eq!(known(&link), (true, false), "refresh_secrets");
        link.refresh_sign_ins().await.expect("the sign-ins answer");
        assert_eq!(known(&link), (true, true), "refresh_sign_ins");
        let checking = link_to(client.clone());
        checking.check_secrets().await.expect("check_secrets");
        assert_eq!(known(&checking), (true, false), "check_secrets");
        let checking = link_to(client.clone());
        checking.check_sign_ins(None).await.expect("check_sign_ins");
        assert_eq!(known(&checking), (false, true), "check_sign_ins");
        let edit = link_to(client.clone());
        edit.set_agent_variable("A2_STAND_IN", pointer.clone())
            .await
            .expect("the edit answers");
        assert_eq!(known(&edit), (true, false), "an edit's read marks it known");
        server.abort();

        // A daemon that refuses every call: nothing becomes known.
        let (client, _closed, server) = stand_in(|_, _| {
            Answer::Now(
                500,
                r#"{"error": "io_error", "message": "a2 made-up reason"}"#,
            )
        })
        .await;
        let link = link_to(client);
        assert!(link.refresh_secrets().await.is_err());
        assert!(link.check_secrets().await.is_err());
        assert!(link.refresh_sign_ins().await.is_err());
        assert!(link.check_sign_ins(None).await.is_err());
        assert!(link
            .set_agent_variable("A2_STAND_IN", pointer)
            .await
            .is_err());
        assert_eq!(known(&link), (false, false), "a failure marks nothing");
        server.abort();
    }

    /// A command that started on one connection and answers after the next
    /// connect marks only its own connection's overview known.
    #[tokio::test]
    async fn a_command_of_an_old_connection_does_not_mark_the_new_one_known() {
        use smithagents_core::daemon::{DaemonInfo, DaemonToken};

        let shared = Arc::new(Shared::default());
        let (tx, _rx) = mpsc::channel(4);
        let cmd = Commander {
            shared: Arc::clone(&shared),
            handle: Handle::current(),
            tx,
        };
        let info = DaemonInfo {
            pid: 0,
            port: 1,
            token: DaemonToken::new("a2-stand-in-token"),
            version: "0.0.0".into(),
            tls: None,
        };
        let connect = |secrets_known: bool, sign_ins_known: bool, programs_known: bool| {
            *lock(&shared.connected) = Some(Live {
                client: Client::new(&info),
                endpoint: Endpoint {
                    port: 1,
                    token: DaemonToken::new("a2-stand-in-token"),
                },
                lost: None,
                secrets_known: Arc::new(AtomicBool::new(secrets_known)),
                sign_ins_known: Arc::new(AtomicBool::new(sign_ins_known)),
                programs_known: Arc::new(AtomicBool::new(programs_known)),
            });
        };
        // A command starts on connection A and holds its read.
        connect(true, true, true);
        let (held_secrets, held_sign_ins, held_programs) = (
            cmd.secrets_known(),
            cmd.sign_ins_known(),
            cmd.programs_known(),
        );
        // Connection B's connect read failed: every overview starts unknown.
        connect(false, false, false);
        // The held reads answer: they mark A's flags, which are gone.
        held_secrets.store(true, Ordering::Release);
        held_sign_ins.store(true, Ordering::Release);
        held_programs.store(true, Ordering::Release);
        // The ticks of B still reread all three.
        assert!(!cmd.secrets_known().load(Ordering::Acquire));
        assert!(!cmd.sign_ins_known().load(Ordering::Acquire));
        assert!(!cmd.programs_known().load(Ordering::Acquire));
        // A command of B marks B's.
        cmd.sign_ins_known().store(true, Ordering::Release);
        assert!(cmd.sign_ins_known().load(Ordering::Acquire));
        cmd.programs_known().store(true, Ordering::Release);
        assert!(cmd.programs_known().load(Ordering::Acquire));
        // Not connected: a throwaway flag, shared with nothing.
        *lock(&shared.connected) = None;
        cmd.sign_ins_known().store(true, Ordering::Release);
        cmd.programs_known().store(true, Ordering::Release);
        connect(false, false, false);
        assert!(!cmd.sign_ins_known().load(Ordering::Acquire));
        assert!(!cmd.programs_known().load(Ordering::Acquire));
    }
}
