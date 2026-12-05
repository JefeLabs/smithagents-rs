//! What the shell's model holds of the runs of plugins' actions: the runs
//! of the daemon the shell is connected to, which is the shown runtime's,
//! as the listings read at connect, a command's answer and the daemon's
//! `action_run_updated` events give them, and the news of the ones that
//! ended or whose plan changed. GPUI-free; the
//! [`ShellModel`](crate::model::ShellModel) drives it.
//!
//! Of two copies of a run the one with the later `updated_at` is kept,
//! whatever order they arrive in; of two with the same `updated_at`, the
//! one held. A run is kept without its inputs: what a person typed is not
//! held here.

use chrono::{DateTime, Utc};
use smithagents_core::action::{ActionRun, RunState};
use smithagents_core::ids::{ActionBatchId, ActionRunId};
use uuid::Uuid;

/// The most news kept; past it the oldest is dropped.
pub const MAX_NEWS: usize = 64;

/// What happened to a run the model held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewsKind {
    /// A run that was open is open no more.
    Ended,
    /// A run now awaits a decision on a plan that is not the one it held.
    PlanChanged,
}

/// One piece of news. Serials rise from 1 and are never used twice, so a
/// reader that remembers the last one it saw is told of each exactly once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunNews {
    pub serial: u64,
    pub run: ActionRunId,
    pub kind: NewsKind,
}

/// The runs of one daemon, as the model has them.
#[derive(Debug, Clone, Default)]
pub struct ActionRunsModel {
    /// Newest proposal first: by `proposed_at`, then by id, both descending.
    runs: Vec<ActionRun>,
    /// A load was applied, and no forget since.
    known: bool,
    /// The run an older page is read before.
    older_before: Option<ActionRunId>,
    /// A listing came back empty: there is nothing older to read.
    complete: bool,
    /// Counts the loads and the forgets: which reading of the listings an
    /// older page is asked for.
    epoch: u64,
    /// The last [`MAX_NEWS`], oldest first.
    news: Vec<RunNews>,
    /// The serial of the last news made; kept when the runs are dropped.
    serial: u64,
}

/// What the runs are ordered by, descending. An id is ordered as its text
/// is: the bytes of a UUID compare as its lower-case hex does.
fn order(run: &ActionRun) -> (DateTime<Utc>, Uuid) {
    (run.proposed_at, run.id.0)
}

/// A conflict that awaits a decision on a new plan.
fn awaits_new_plan(run: &ActionRun) -> bool {
    run.state == RunState::Conflict && run.approvable()
}

impl ActionRunsModel {
    /// An `ActionRunsLoaded` was applied, and no `ActionRunsUnknown` since.
    pub fn known(&self) -> bool {
        self.known
    }

    /// Every run held, newest proposal first (ties broken by id, the later
    /// text first), as the daemon lists them.
    pub fn runs(&self) -> &[ActionRun] {
        &self.runs
    }

    /// The run `id`, if the model holds it.
    pub fn run(&self, id: ActionRunId) -> Option<&ActionRun> {
        self.runs.iter().find(|run| run.id == id)
    }

    /// The runs held of batch `id`, in the order held.
    pub fn batch(&self, id: ActionBatchId) -> Vec<&ActionRun> {
        self.runs.iter().filter(|run| run.batch_id == id).collect()
    }

    /// How many runs held await a decision.
    pub fn awaiting(&self) -> usize {
        self.runs.iter().filter(|run| run.approvable()).count()
    }

    /// The first run held that is open, of `plugin`'s `action` on
    /// `resource` and the record `target`; `None` matches a run with none.
    pub fn open_run(
        &self,
        plugin: &str,
        action: &str,
        resource: Option<&str>,
        target: Option<&str>,
    ) -> Option<&ActionRun> {
        self.runs.iter().find(|run| {
            run.is_open()
                && run.plugin_id == plugin
                && run.action == action
                && run.resource.as_deref() == resource
                && run.target.as_ref().map(|t| t.id.as_str()) == target
        })
    }

    /// The run to read an older page before: the last run of the newest
    /// listing, or of the last older page that held any.
    pub fn older_before(&self) -> Option<ActionRunId> {
        self.older_before
    }

    /// An older page, or the newest listing, came back empty: nothing
    /// older is left to read.
    pub fn complete(&self) -> bool {
        self.complete
    }

    /// The last [`MAX_NEWS`], oldest first.
    pub fn news(&self) -> &[RunNews] {
        &self.news
    }

    /// Which reading of the listings the model holds, a count that rises
    /// with each `ActionRunsLoaded` and each `ActionRunsUnknown`; an older
    /// page is asked for at one and answered with it, and is not applied
    /// when the count has risen since.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// The two listings read at connect: the newest runs, and the runs
    /// that await a decision. Runs held from before stay, each unless a
    /// listing has a later copy; but a run held as awaiting a decision that
    /// is in neither listing is dropped (it ended while the app did not
    /// know), unless it was proposed after the newest listing's newest run
    /// (an event told of it since the listings were read). Returns whether
    /// anything held changed.
    pub(crate) fn load(&mut self, newest: Vec<ActionRun>, awaiting: Vec<ActionRun>) -> bool {
        let older_before = newest.last().map(|run| run.id);
        let complete = newest.is_empty();
        self.epoch += 1;
        let head = newest.first().map(order);
        let before = self.runs.len();
        self.runs.retain(|held| {
            !held.approvable()
                || newest.iter().chain(&awaiting).any(|run| run.id == held.id)
                || head.is_some_and(|head| order(held) > head)
        });
        let dropped = self.runs.len() != before;
        let mut changed = dropped;
        changed |= self.upsert(newest);
        changed |= self.upsert(awaiting);
        changed |= !std::mem::replace(&mut self.known, true);
        changed |= std::mem::replace(&mut self.older_before, older_before) != older_before;
        changed |= std::mem::replace(&mut self.complete, complete) != complete;
        changed
    }

    /// The page read before [`Self::older_before`], asked for when the
    /// model's epoch was `epoch`: the next page is read before its last
    /// run, and an empty page is the end. A page asked for at another
    /// epoch is dropped whole: it was read before listings the model no
    /// longer holds, and would move where the next page is read from.
    /// Returns whether anything held changed.
    pub(crate) fn load_older(&mut self, epoch: u64, page: Vec<ActionRun>) -> bool {
        if epoch != self.epoch {
            return false;
        }
        let last = page.last().map(|run| run.id);
        let mut changed = self.upsert(page);
        match last {
            Some(_) => changed |= std::mem::replace(&mut self.older_before, last) != last,
            None => changed |= !std::mem::replace(&mut self.complete, true),
        }
        changed
    }

    /// Runs as a command's answer or an event has them. Returns whether
    /// anything held changed.
    pub(crate) fn upsert(&mut self, runs: Vec<ActionRun>) -> bool {
        let mut changed = false;
        for run in runs {
            changed |= self.merge(run);
        }
        changed
    }

    /// Drops the runs, which may be of a daemon that has restarted since,
    /// and what was known of the listings. The news and its serial stay.
    /// Returns whether anything held changed.
    pub(crate) fn forget(&mut self) -> bool {
        let changed =
            self.known || !self.runs.is_empty() || self.older_before.is_some() || self.complete;
        self.epoch += 1;
        self.runs.clear();
        self.known = false;
        self.older_before = None;
        self.complete = false;
        changed
    }

    /// Takes `run` in when none of its id is held, or when it changed
    /// later than the copy held; tells the news of a copy it replaces.
    /// Returns whether it was taken in.
    fn merge(&mut self, mut run: ActionRun) -> bool {
        run.inputs = None;
        if let Some(at) = self.runs.iter().position(|held| held.id == run.id) {
            let held = &self.runs[at];
            if run.updated_at <= held.updated_at {
                return false;
            }
            let kind = if held.is_open() && !run.is_open() {
                Some(NewsKind::Ended)
            } else if awaits_new_plan(&run)
                && !(awaits_new_plan(held) && held.plan_digest == run.plan_digest)
            {
                Some(NewsKind::PlanChanged)
            } else {
                None
            };
            self.runs.remove(at);
            if let Some(kind) = kind {
                self.tell(run.id, kind);
            }
        }
        let at = self.runs.partition_point(|held| order(held) > order(&run));
        self.runs.insert(at, run);
        true
    }

    fn tell(&mut self, run: ActionRunId, kind: NewsKind) {
        self.serial += 1;
        if self.news.len() == MAX_NEWS {
            self.news.remove(0);
        }
        self.news.push(RunNews {
            serial: self.serial,
            run,
            kind,
        });
    }
}
