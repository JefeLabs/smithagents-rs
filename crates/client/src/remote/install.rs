//! The steps of an install, an upgrade, a reinstall and a restart of the
//! daemon on another machine, in order ([`run_install`]), and what would
//! stop one ([`install_stops`]).
//!
//! The order is what keeps a daemon that works there working:
//! - nothing there is stopped, replaced or written before every check
//!   passed: the machine is checked first ([`Remote::check_machine`], which
//!   changes nothing), and what would stop the run is asked of that check
//!   before anything is copied;
//! - a run whose question said that nothing runs there ([`Asked`]) stops
//!   at the check when a daemon runs there, before that daemon is asked
//!   anything or anything is stopped: no question said it would stop;
//! - a daemon that runs there is asked what it is
//!   ([`Remote::ask_running`]) before anything could stop it: one that
//!   answers newer is never stopped, an install stops none, and one that
//!   does not answer is stopped only after the owner was asked again
//!   ([`Unanswered`]);
//! - the daemon there is stopped only by [`Remote::activate`], asked only
//!   right after a copy that answered Ok in the same run, or by a restart's
//!   [`Remote::stop`]: a `bin.new` an earlier run left there is never put
//!   in `bin`'s place by a run that copied nothing;
//! - a newer daemon is never replaced, nor stopped, by any kind of run, and
//!   a copy that fails leaves the daemon that runs there running;
//! - each step is told as running, then as done or failed, once each and
//!   in order; after a failure nothing more is told, and nothing more is
//!   asked of the [`Remote`].
//!
//! The tools' call and the connection of its own keep their own failures in
//! the [`MachineCheck`]; neither stops a run. Nothing here logs.

use std::sync::atomic::{AtomicBool, Ordering};

use smithagents_core::daemon::{DaemonInfo, DaemonVersion};
use smithagents_core::text;

use super::bundle::{tar_len, Bundle, BundleError, BundleRoots};
use super::check::{version_order, DaemonFound, VersionOrder};
use super::error::RemoteError;
use super::machine::MachineCheck;
use super::ops::Remote;
use super::ssh::clean;

/// What a copy needs free there beyond the bundle's own size: 100 MB.
const ROOM_TO_SPARE: u64 = 100_000_000;
/// The most characters kept of each word the other machine said for its
/// kind (`os`, `arch`) in [`RemoteError::NoBundle`], as the app shows them.
const KIND_WORD_CHARS: usize = 32;

/// What a run does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    /// Puts this app's daemon there where none is, or one that cannot be
    /// used, and starts it; stops at an older one (the owner goes through
    /// [`InstallKind::Upgrade`], which asks first).
    Install,
    /// As [`InstallKind::Install`], and replaces an older daemon too.
    Upgrade,
    /// Copies this app's daemon there whatever is there, but a newer one.
    Reinstall,
    /// Stops this app's daemon there and starts it again; copies nothing.
    Restart,
}

/// What a run does with a daemon that runs there and did not answer its question, when the
/// run would stop it (B3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unanswered {
    /// It ends at the check with `DidNotAnswer`: the owner is asked again first.
    Refuse,
    /// It goes on: the owner said yes to a question that said it did not answer.
    Proceed,
}

/// What the owner was asked before this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asked {
    /// What the run does with a daemon that runs there and does not answer.
    pub unanswered: Unanswered,
    /// The question said that nothing runs there, so nothing would be
    /// stopped: a daemon found running there ends the run at the check
    /// with `RunsThere`.
    pub nothing_runs: bool,
}

/// The client's steps; the app adds "Connect" and "Add the repository".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Ssh,
    Check,
    Copy,
    Start,
}

impl InstallKind {
    /// Its steps, in order: a restart has no copy.
    pub fn steps(self) -> &'static [Step] {
        match self {
            InstallKind::Restart => &[Step::Ssh, Step::Check, Step::Start],
            InstallKind::Install | InstallKind::Upgrade | InstallKind::Reinstall => {
                &[Step::Ssh, Step::Check, Step::Copy, Step::Start]
            }
        }
    }
}

/// What a run tells, as it goes.
#[derive(Debug, Clone, PartialEq)]
pub enum InstallEvent {
    Running(Step),
    /// `done`: the tar stream's bytes `ssh` took so far; `total`: `tar_len(&bundle)`, the
    /// stream's exact length, so the progress a person sees never ends above its total.
    Progress {
        done: u64,
        total: u64,
    },
    Done(Step, StepNote),
    Failed(Step, RemoteError),
    /// The daemon that runs there did not answer what it is, and the run
    /// goes on: it stops nothing, or the owner said yes to stopping it.
    /// Told once, while `Check` runs, right before it is done.
    Unanswered,
}

/// What a step that is done says.
#[derive(Debug, Clone, PartialEq)]
pub enum StepNote {
    None,
    /// The check of the machine (Check).
    Machine(Box<MachineCheck>),
    /// The copy, its tar stream's length.
    Copied {
        bytes: u64,
    },
    /// This app's daemon was there already: nothing was copied.
    AlreadyInstalled,
    /// The lockfile of the daemon running there now.
    Started(DaemonInfo),
}

/// What would stop a run of `kind` on the machine `check` describes, each, in the order the
/// steps meet them (see the rules). Empty: nothing would.
///
/// The check's first: a newer daemon, for every kind (`Newer`); an older
/// one, for an install (`Older`: the owner goes through an upgrade, which
/// asks first) and a restart (a restart replaces nothing); for a restart,
/// no daemon (`NotInstalled`) or one that cannot be used (`Unusable`). Then
/// the copy's, when one is needed (for a reinstall, or where the daemon is
/// missing, cannot be used or is older, and never for a restart): no `tar`
/// there (`NoTar`), a home that cannot be written (`NotWritable`), a home
/// where nothing can tell what is mounted (`CannotTellMounts`: the copy and
/// the activation would refuse every folder there, the copy's own
/// `bin.new` too, so it is said before 48 MB are copied), a `bin`
/// in it that is not SmithAgents' own (`ForeignBin`, or `StrayInBin` naming
/// what else it holds where it holds the daemon's program:
/// [`super::Machine::bin_refusal`]; the copy and the activation would
/// refuse it, so the run refuses before a byte is copied, and nothing is
/// removed for the owner), no bundle on this computer for that kind of
/// machine (`NoBundle`) or one that cannot be copied (`BadBundle`), and, with a
/// bundle found, less free there than its size and 100 MB (`NoRoom`). What
/// was not read there (the free space, whether the home can be written,
/// what `bin` is) stops nothing.
pub fn install_stops(
    check: &MachineCheck,
    kind: InstallKind,
    bundles: &BundleRoots,
    expected: &DaemonVersion,
) -> Vec<RemoteError> {
    plan(check, kind, bundles, expected)
        .stops()
        .into_iter()
        .map(|(_, error)| error)
        .collect()
}

/// Runs `kind`'s steps on `remote`, telling `events` each; the daemon running at the end.
///
/// `Ssh` and `Check` are one call, [`Remote::check_machine`]: `Ssh` is done
/// once the machine's first call answered (its `connected`; a [`Remote`]
/// that never tells it, a test's, is told both when the check returns). A
/// failure of SSH itself (`SshMissing`, `SshFailed`, `SshTimedOut`) before
/// that fails `Ssh`, any other `Check`. Then the first of [`install_stops`]
/// fails its step (`Check`, or `Copy`).
///
/// Before those, when the owner's question said that nothing runs there
/// (`asked.nothing_runs`) and the check finds a daemon running there (its
/// lockfile), `Check` fails with `RunsThere`, for every kind: that daemon
/// is asked nothing, and nothing is copied or stopped. With
/// `nothing_runs` false, nothing of this applies.
///
/// When nothing of those stops the run and a daemon runs there (the
/// check's lockfile), it is asked what it is ([`Remote::ask_running`],
/// once) before `Check` is done. A failure of the question other than
/// `NotAnswering` (SSH's own, the forward's, an answer that could not be
/// read, `NoLocalRelay`) fails `Check` as itself, for every kind and
/// whatever `asked.unanswered` says: the daemon was never asked. Otherwise
/// its answer (in the rules below, `asked`; it "did not answer" for
/// `NotAnswering`) decides, in this order:
/// 1. `asked` newer than `expected`: `Check` fails with `Newer`, for every
///    kind, whatever the program file there is;
/// 2. an install that copies (the file there is missing or cannot be
///    used): `Older` when `asked` is older, else `RunsWithoutProgram`, also
///    when it did not answer: an install stops no daemon;
/// 3. an install, the file this app's, `asked` older: `Older`;
/// 4. an upgrade, the file this app's, `asked` older: `Start` stops it
///    ([`Remote::stop`]) and starts it ([`Remote::start`]), as a restart
///    does;
/// 5. it did not answer, and the run would stop it (an upgrade or a
///    reinstall that activates, a restart): with [`Unanswered::Refuse`]
///    `Check` fails with `DidNotAnswer`, nothing copied or stopped; with
///    [`Unanswered::Proceed`] the run goes on;
/// 6. otherwise the run goes on.
///
/// "Did not answer" is never read as older or as this app's. Nothing of
/// the answer is logged. When it did not answer and the run goes on (rule
/// 5 with `Proceed`, or rule 6), [`InstallEvent::Unanswered`] is told once,
/// right before `Check` is done, so that a run that ends well is never read
/// as one whose daemon answered; never when it answered, when nothing runs
/// there, or when the run ends at the check.
///
/// The copy, when one is needed, tells its [`InstallEvent::Progress`];
/// otherwise `Copy` is done [`StepNote::AlreadyInstalled`]. `Start` is
/// [`Remote::activate`] right after a copy, for a restart (and rule 4)
/// [`Remote::stop`] then [`Remote::start`], and else [`Remote::start`].
/// Err: the step that failed and why, which was the last event told.
///
/// No start of the same home may run from before the copy until the run
/// has ended: the caller holds its own link to that daemon off for the
/// whole run (it closes the link before and opens it again after), since
/// nothing here can. A daemon still starting has written no lockfile yet,
/// so the activation's stop does not see it; and a start that lands
/// between the stop's last look and the moves launches the old `bin`: the
/// new daemon then ends with code 3 (another holds the home), the start's
/// body waits for the old program's lockfile, and the activation answers
/// Ok with the old program running.
// The error is told once per install, never in a loop: its size costs nothing.
#[allow(clippy::result_large_err)]
pub async fn run_install(
    remote: &dyn Remote,
    kind: InstallKind,
    bundles: &BundleRoots,
    expected: &DaemonVersion,
    asked: Asked,
    events: &(dyn Fn(InstallEvent) + Send + Sync),
) -> Result<DaemonInfo, (Step, RemoteError)> {
    events(InstallEvent::Running(Step::Ssh));
    let told = AtomicBool::new(false);
    // "Connect over SSH" is done, and the check runs: told once.
    let connected = || {
        if !told.swap(true, Ordering::SeqCst) {
            events(InstallEvent::Done(Step::Ssh, StepNote::None));
            events(InstallEvent::Running(Step::Check));
        }
    };
    let check = match remote.check_machine(&connected).await {
        Ok(check) => check,
        Err(error) if ssh_failure(&error) && !told.load(Ordering::SeqCst) => {
            return failed(events, Step::Ssh, error)
        }
        Err(error) => {
            connected();
            return failed(events, Step::Check, error);
        }
    };
    connected();
    // The question said that nothing runs there, and something does: no
    // question said it would stop.
    if asked.nothing_runs && check.check.running.is_some() {
        return failed(events, Step::Check, RemoteError::RunsThere);
    }
    let copy = match plan(&check, kind, bundles, expected) {
        Plan::Stopped {
            first: (Step::Check, error),
            ..
        } => return failed(events, Step::Check, error),
        Plan::Stopped {
            first: (step, error),
            ..
        } => {
            events(InstallEvent::Done(
                Step::Check,
                StepNote::Machine(Box::new(check)),
            ));
            // A stop of a later step (the copy's): that step starts, and fails.
            events(InstallEvent::Running(step));
            return failed(events, step, error);
        }
        Plan::Clear(copy) => copy,
    };
    let mut restart = kind == InstallKind::Restart;
    let unanswered = asked.unanswered;
    if let Some(info) = &check.check.running {
        let answer = match remote.ask_running(info).await {
            Ok(version) => Some(version),
            // Only this is "did not answer": the daemon was reached, or
            // its port was, and gave no answer of its own.
            Err(RemoteError::NotAnswering { .. }) => None,
            // SSH's own failure, the forward's, an answer that could not be
            // read, a relay that could not open here: the daemon was never
            // asked, so nothing is decided about it.
            Err(error) => return failed(events, Step::Check, error),
        };
        let answered = answer.is_some();
        let copies = matches!(copy, Copying::Bundle(_));
        match after_the_question(kind, copies, answer, expected, unanswered) {
            Ok(GoOn::AsPlanned) => {}
            Ok(GoOn::Restarting) => restart = true,
            Err(error) => return failed(events, Step::Check, error),
        }
        if !answered {
            events(InstallEvent::Unanswered);
        }
    }
    events(InstallEvent::Done(
        Step::Check,
        StepNote::Machine(Box::new(check)),
    ));
    let copied = match copy {
        Copying::Bundle(bundle) => {
            events(InstallEvent::Running(Step::Copy));
            let total = tar_len(&bundle);
            let progress = |done: u64| {
                // The count is the bytes `ssh` took of a stream of exactly
                // `total`: one above it is a miscount, which a test build
                // shows rather than a full bar while bytes still go.
                debug_assert!(
                    done <= total,
                    "the copy counted more than its stream: {done} of {total}"
                );
                events(InstallEvent::Progress {
                    done: done.min(total),
                    total,
                })
            };
            if let Err(error) = remote.copy(&bundle, expected, &progress).await {
                return failed(events, Step::Copy, error);
            }
            events(InstallEvent::Done(
                Step::Copy,
                StepNote::Copied { bytes: total },
            ));
            true
        }
        Copying::NotNeeded => {
            if kind.steps().contains(&Step::Copy) {
                events(InstallEvent::Running(Step::Copy));
                events(InstallEvent::Done(Step::Copy, StepNote::AlreadyInstalled));
            }
            false
        }
    };
    events(InstallEvent::Running(Step::Start));
    let started = if copied {
        remote.activate().await
    } else if restart {
        match remote.stop().await {
            Ok(()) => remote.start().await,
            Err(error) => Err(error),
        }
    } else {
        remote.start().await
    };
    match started {
        Ok(info) => {
            events(InstallEvent::Done(
                Step::Start,
                StepNote::Started(info.clone()),
            ));
            Ok(info)
        }
        Err(error) => failed(events, Step::Start, error),
    }
}

/// How a run that its question did not stop goes on.
#[derive(Debug, PartialEq, Eq)]
enum GoOn {
    /// As the check planned it.
    AsPlanned,
    /// Its start stops the daemon there first, as a restart's does (rule 4).
    Restarting,
}

/// The rules of [`run_install`] for a daemon that runs there, in their
/// order: `asked` is its answer, None when it did not answer
/// (`NotAnswering`, and nothing else), and `copies` whether the run copies
/// (and so activates).
fn after_the_question(
    kind: InstallKind,
    copies: bool,
    asked: Option<DaemonVersion>,
    expected: &DaemonVersion,
    unanswered: Unanswered,
) -> Result<GoOn, RemoteError> {
    let order = asked
        .as_ref()
        .map(|running| version_order(running, expected));
    let needed = || expected.clone();
    match (kind, asked, order) {
        // 1.
        (_, Some(running), Some(VersionOrder::Newer)) => Err(RemoteError::Newer {
            running,
            needed: needed(),
        }),
        // 2 and 3.
        (InstallKind::Install, Some(running), Some(VersionOrder::Older)) => {
            Err(RemoteError::Older {
                running,
                needed: needed(),
            })
        }
        // 2: an install stops no daemon.
        (InstallKind::Install, _, _) if copies => Err(RemoteError::RunsWithoutProgram),
        // 4.
        (InstallKind::Upgrade, Some(_), Some(VersionOrder::Older)) if !copies => {
            Ok(GoOn::Restarting)
        }
        // 5.
        (_, None, _) if copies || kind == InstallKind::Restart => match unanswered {
            Unanswered::Refuse => Err(RemoteError::DidNotAnswer),
            Unanswered::Proceed => Ok(GoOn::AsPlanned),
        },
        // 6.
        _ => Ok(GoOn::AsPlanned),
    }
}

/// Tells `step` failed with `error`, and gives both.
#[allow(clippy::result_large_err)]
fn failed(
    events: &(dyn Fn(InstallEvent) + Send + Sync),
    step: Step,
    error: RemoteError,
) -> Result<DaemonInfo, (Step, RemoteError)> {
    events(InstallEvent::Failed(step, error.clone()));
    Err((step, error))
}

/// A failure of SSH itself, rather than of what ran there.
fn ssh_failure(error: &RemoteError) -> bool {
    matches!(
        error,
        RemoteError::SshMissing | RemoteError::SshFailed { .. } | RemoteError::SshTimedOut
    )
}

/// What the check decides for a run: what stops it, or, when nothing does,
/// the copy it makes. A plan cannot hold a copy that is needed with no
/// bundle to make it from: that is a stop.
enum Plan {
    /// What stops the run, each with the step it fails, in the order the
    /// steps meet them: `first`, then `rest`.
    Stopped {
        first: (Step, RemoteError),
        rest: Vec<(Step, RemoteError)>,
    },
    /// Nothing stops it.
    Clear(Copying),
}

/// The copy of a run that nothing stops.
enum Copying {
    /// None: this app's daemon is there already, or the run is a restart.
    NotNeeded,
    /// The bundle to copy.
    Bundle(Bundle),
}

impl Plan {
    /// Stopped by `stops`, in order, if there are any; else clear, with
    /// `copy`.
    fn of(stops: Vec<(Step, RemoteError)>, copy: Copying) -> Plan {
        let mut stops = stops.into_iter();
        match stops.next() {
            Some(first) => Plan::Stopped {
                first,
                rest: stops.collect(),
            },
            None => Plan::Clear(copy),
        }
    }

    /// Stopped by `stops`, then by `last`.
    fn stopped_by(stops: Vec<(Step, RemoteError)>, last: (Step, RemoteError)) -> Plan {
        let mut stops = stops.into_iter();
        match stops.next() {
            Some(first) => Plan::Stopped {
                first,
                rest: stops.chain([last]).collect(),
            },
            None => Plan::Stopped {
                first: last,
                rest: Vec::new(),
            },
        }
    }

    /// Every stop, in order; none for a clear plan.
    fn stops(self) -> Vec<(Step, RemoteError)> {
        match self {
            Plan::Stopped { first, rest } => std::iter::once(first).chain(rest).collect(),
            Plan::Clear(_) => Vec::new(),
        }
    }
}

/// The rules of [`install_stops`], each stop with its step.
fn plan(
    check: &MachineCheck,
    kind: InstallKind,
    bundles: &BundleRoots,
    expected: &DaemonVersion,
) -> Plan {
    let daemon = &check.check.daemon;
    let order = match daemon {
        DaemonFound::Found(running) => Some(version_order(running, expected)),
        DaemonFound::Missing | DaemonFound::Unusable => None,
    };
    let mut stops = Vec::new();
    if let DaemonFound::Found(running) = daemon {
        let versions = || (running.clone(), expected.clone());
        match order {
            Some(VersionOrder::Newer) => {
                let (running, needed) = versions();
                stops.push((Step::Check, RemoteError::Newer { running, needed }));
            }
            Some(VersionOrder::Older)
                if matches!(kind, InstallKind::Install | InstallKind::Restart) =>
            {
                let (running, needed) = versions();
                stops.push((Step::Check, RemoteError::Older { running, needed }));
            }
            _ => {}
        }
    }
    if kind == InstallKind::Restart {
        match daemon {
            DaemonFound::Missing => stops.push((Step::Check, RemoteError::NotInstalled)),
            DaemonFound::Unusable => stops.push((Step::Check, RemoteError::Unusable)),
            DaemonFound::Found(_) => {}
        }
    }
    let copy_needed = match kind {
        InstallKind::Restart => false,
        InstallKind::Reinstall => true,
        InstallKind::Install | InstallKind::Upgrade => {
            matches!(order, None | Some(VersionOrder::Older))
        }
    };
    if !copy_needed {
        return Plan::of(stops, Copying::NotNeeded);
    }
    let machine = &check.machine;
    if !machine.tar {
        stops.push((Step::Copy, RemoteError::NoTar));
    }
    if machine.writable == Some(false) {
        stops.push((Step::Copy, RemoteError::NotWritable));
    }
    if !machine.mounts_known {
        stops.push((Step::Copy, RemoteError::CannotTellMounts));
    }
    if let Some(refusal) = machine.bin_refusal() {
        stops.push((Step::Copy, refusal));
    }
    match bundles.find(&check.check.os, &check.check.arch) {
        Ok(bundle) => {
            let needed = bundle.size.saturating_add(ROOM_TO_SPARE);
            if let Some(free) = machine.free_bytes.filter(|free| *free < needed) {
                stops.push((Step::Copy, RemoteError::NoRoom { free, needed }));
            }
            Plan::of(stops, Copying::Bundle(bundle))
        }
        Err(error) => Plan::stopped_by(
            stops,
            (
                Step::Copy,
                bundle_stop(error, &check.check.os, &check.check.arch),
            ),
        ),
    }
}

/// What a bundle that cannot be found or read stops a copy with. `os` and
/// `arch` are the other machine's words, kept as one line of at most 32
/// characters each (`text::line`), as the app shows them: the error is
/// cloned into [`InstallEvent::Failed`], whose `Debug` prints them. A
/// [`BundleError`] is never printed: its fields make
/// `BadBundle`'s reason, `<the file, relative to the bundle's folder>:
/// <what is wrong>`, the name and an io error's text each cleaned and
/// bounded as `ssh`'s last line is.
fn bundle_stop(error: BundleError, os: &str, arch: &str) -> RemoteError {
    let (path, file, what) = match error {
        BundleError::NoBundle { folder } => {
            return RemoteError::NoBundle {
                os: text::line(os, KIND_WORD_CHARS),
                arch: text::line(arch, KIND_WORD_CHARS),
                folder,
            }
        }
        BundleError::NotAFile { folder, file } => (
            folder,
            file,
            "is not a plain file or folder where one belongs".to_owned(),
        ),
        BundleError::TooLong { folder, file } => {
            (folder, file, "has a name too long to copy".to_owned())
        }
        BundleError::Io {
            folder,
            file,
            source,
        } => (
            folder,
            file,
            format!("could not be read: {}", clean(&source.to_string())),
        ),
        BundleError::BadName { folder, file } => {
            (folder, file, "has a name that is not plain text".to_owned())
        }
        BundleError::TooLarge { folder, file } => (
            folder,
            file,
            "is too large to copy (8 GiB or more)".to_owned(),
        ),
    };
    RemoteError::BadBundle {
        path,
        reason: format!("{}: {what}", clean(&file.to_string_lossy())),
    }
}
