//! The rules that turn readings, limits, usage and plan readings into holds.
//! Every input is an argument: nothing here reads a clock, the machine or
//! the store, so the design's tables are tested as tables.

use std::collections::VecDeque;

use chrono::{DateTime, TimeDelta, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::ids::RepoId;
use smithagents_core::limits::{
    DiskReading, Hold, Limits, MemoryReading, PeriodUsage, PlanStatus, PlanWindow, GIB,
};

use super::StartGate;

/// How far back the CPU mean looks.
pub const CPU_WINDOW: TimeDelta = TimeDelta::seconds(60);
/// The least time between two starts while starts are spaced.
pub const SPACING: TimeDelta = TimeDelta::seconds(60);
/// How long after its reading a reset time is still believed: the plan's
/// longest window is 7 days.
pub const PLAN_RESET_MAX: TimeDelta = TimeDelta::days(8);
/// When the queue tries again after a `rejected` reading whose reset time is
/// not believed, counted from the reading.
pub const PLAN_RETRY_AFTER: TimeDelta = TimeDelta::minutes(30);
/// How long a reading with no reset time, or one not believed, is shown.
pub const PLAN_SHOWN_MAX: TimeDelta = TimeDelta::days(8);
/// The disks are read on the first sample and then every `DISKS_EVERY`-th:
/// every 30 seconds, at one sample every 5.
pub const DISKS_EVERY: u64 = 6;

/// The machine as last read. `None` is a reading that cannot be taken, and
/// holds nothing.
#[derive(Debug, Clone, Copy)]
pub struct Readings<'a> {
    /// The mean CPU use of the last minute, 0 to 100 ([`CpuWindow::mean`]).
    pub cpu_mean: Option<f64>,
    pub memory: Option<MemoryReading>,
    /// The disk that holds the daemon's home.
    pub home_disk: Option<DiskReading>,
    /// The disk that holds each repository's folder.
    pub repo_disks: &'a [(RepoId, Option<DiskReading>)],
}

/// Everything the holds are decided on.
#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    pub now: DateTime<Utc>,
    pub limits: &'a Limits,
    pub machine: Readings<'a>,
    /// The newest reading of each plan window, oldest `seen_at` first, as
    /// the store gives them.
    pub plan: &'a [PlanWindow],
    /// The usage of the day and of the week `now` is in.
    pub day: &'a PeriodUsage,
    pub week: &'a PeriodUsage,
    /// When an intent's agent last started, if one has since the monitor did.
    pub last_start: Option<DateTime<Utc>>,
    /// When the monitor started.
    pub started_at: DateTime<Utc>,
}

/// The holds, in the order of the design: `plan`, `tokens_week`,
/// `tokens_day`, `disk` of the home, `memory`, `cpu`, `spacing`, then the
/// `disk` holds of repositories. A limit that is off, or a reading that is
/// `None`, holds nothing.
pub fn holds(inputs: &Inputs<'_>) -> Vec<Hold> {
    let Inputs {
        now,
        limits,
        machine,
        plan,
        day,
        week,
        last_start,
        started_at,
    } = *inputs;
    let mut holds = Vec::new();
    if limits.hold_on_plan_limit {
        holds.extend(plan_holds(plan, now));
    }
    if let Some(budget) = reached(limits.tokens_per_week, week) {
        holds.push(Hold::TokensWeek {
            used: week.counted_tokens,
            budget,
            until: week.to,
        });
    }
    if let Some(budget) = reached(limits.tokens_per_day, day) {
        holds.push(Hold::TokensDay {
            used: day.counted_tokens,
            budget,
            until: day.to,
        });
    }
    holds.extend(disk_hold(None, machine.home_disk, limits.disk_min_free_gb));
    if let (Some(min_free_gb), Some(memory)) = (limits.memory_min_free_gb, machine.memory) {
        if memory.available_bytes < floor(min_free_gb) {
            holds.push(Hold::Memory {
                available_bytes: memory.available_bytes,
                min_free_gb,
            });
        }
    }
    if let (Some(max_percent), Some(percent)) = (limits.cpu_max_percent, machine.cpu_mean) {
        if percent > f64::from(max_percent) {
            holds.push(Hold::Cpu {
                percent,
                max_percent,
            });
        }
    }
    holds.extend(spacing(limits, now, last_start, started_at));
    holds.extend(machine.repo_disks.iter().filter_map(|&(repo_id, reading)| {
        disk_hold(Some(repo_id), reading, limits.disk_min_free_gb)
    }));
    holds
}

/// The budget, when the period's counted tokens have reached it.
fn reached(budget: Option<u64>, period: &PeriodUsage) -> Option<u64> {
    budget.filter(|&budget| period.counted_tokens >= budget)
}

/// A floor in GB, in bytes.
fn floor(min_free_gb: u32) -> u64 {
    u64::from(min_free_gb).saturating_mul(GIB)
}

/// The `disk` hold of the home (`repo_id: None`) or of a repository, when
/// its free space is below the floor.
fn disk_hold(
    repo_id: Option<RepoId>,
    reading: Option<DiskReading>,
    min_free_gb: Option<u32>,
) -> Option<Hold> {
    let (min_free_gb, reading) = (min_free_gb?, reading?);
    (reading.available_bytes < floor(min_free_gb)).then_some(Hold::Disk {
        repo_id,
        available_bytes: reading.available_bytes,
        min_free_gb,
    })
}

/// The `spacing` hold: while starts are spaced, until [`SPACING`] after the
/// later of the last start and, with a CPU limit, the monitor's own start,
/// so the CPU window is full before anything starts.
fn spacing(
    limits: &Limits,
    now: DateTime<Utc>,
    last_start: Option<DateTime<Utc>>,
    started_at: DateTime<Utc>,
) -> Option<Hold> {
    if !limits.spaces_starts() {
        return None;
    }
    let monitor_start = limits.cpu_max_percent.map(|_| started_at);
    let latest = [last_start, monitor_start].into_iter().flatten().max()?;
    (now - latest < SPACING).then(|| Hold::Spacing {
        until: latest + SPACING,
    })
}

/// The reading's reset time when it is believed: after the reading and at
/// most [`PLAN_RESET_MAX`] after it. Holding and showing both go by it.
fn believed_reset(reading: &PlanWindow) -> Option<DateTime<Utc>> {
    believed_reset_at(reading.resets_at, reading.seen_at)
}

/// [`believed_reset`] on bare times: `resets_at` when it is after `seen_at`
/// and at most [`PLAN_RESET_MAX`] after it. A program's hold goes by it too,
/// so the two never disagree about a reset time.
pub fn believed_reset_at(
    resets_at: Option<DateTime<Utc>>,
    seen_at: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    resets_at.filter(|&reset| reset > seen_at && reset - seen_at <= PLAN_RESET_MAX)
}

/// One plan hold per program whose newest reading (the later in `plan` of
/// equal `seen_at`, among that program's windows) is `rejected` and not
/// ended, in the order of [`AgentProgram::ALL`]. A program's reading never
/// decides for another program. A hold ends at its reset time; a reset time
/// that is missing, not after the reading or more than [`PLAN_RESET_MAX`]
/// after it is not believed, and the hold then ends [`PLAN_RETRY_AFTER`]
/// after the reading.
pub fn plan_holds(plan: &[PlanWindow], now: DateTime<Utc>) -> Vec<Hold> {
    AgentProgram::ALL
        .into_iter()
        .filter_map(|program| {
            // `max_by_key` gives the last of equal keys: the later in `plan`.
            let newest = plan
                .iter()
                .filter(|w| w.program == program)
                .max_by_key(|w| w.seen_at)?;
            if newest.status != PlanStatus::Rejected {
                return None;
            }
            let resets_at = believed_reset(newest);
            let until = resets_at.unwrap_or(newest.seen_at + PLAN_RETRY_AFTER);
            (now < until).then(|| Hold::Plan {
                program,
                window: newest.window.clone(),
                resets_at,
                until,
            })
        })
        .collect()
}

/// The readings the status shows, sorted by program (in the order of
/// [`AgentProgram::ALL`]) and then window name: each until its reset time
/// passes when that is believed (as [`plan_holds`] believes it), else for
/// [`PLAN_SHOWN_MAX`] after it was read. So a `plan` hold always names a
/// window the status shows.
pub fn shown_plan(plan: &[PlanWindow], now: DateTime<Utc>) -> Vec<PlanWindow> {
    let mut shown: Vec<PlanWindow> = plan
        .iter()
        .filter(|w| match believed_reset(w) {
            Some(reset) => now < reset,
            None => now - w.seen_at < PLAN_SHOWN_MAX,
        })
        .cloned()
        .collect();
    shown.sort_by(|a, b| (a.program, &a.window).cmp(&(b.program, &b.window)));
    shown
}

/// The holds on every intent, the programs a `plan` hold keeps waiting and
/// the repositories a `disk` hold keeps waiting. A plan hold is its
/// program's, whatever [`Hold::on_every_intent`] says for the app.
pub fn split(holds: &[Hold]) -> StartGate {
    let mut gate = StartGate::default();
    for hold in holds {
        match hold {
            Hold::Plan { program, .. } => {
                gate.programs.insert(*program);
            }
            Hold::Disk {
                repo_id: Some(repo_id),
                ..
            } => {
                gate.repos.insert(*repo_id);
            }
            _ if hold.on_every_intent() => gate.all.push(hold.clone()),
            _ => {}
        }
    }
    gate
}

/// The CPU samples of the last minute, each with when it was taken.
#[derive(Debug, Default)]
pub struct CpuWindow {
    /// Oldest first; `None` where the sample could not be taken.
    samples: VecDeque<(DateTime<Utc>, Option<f32>)>,
}

impl CpuWindow {
    /// Keeps `percent` taken at `at`; drops samples older than [`CPU_WINDOW`]
    /// before it, and those taken after it: the clock stepped back, and they
    /// would stay in the mean for as long as the step.
    pub fn push(&mut self, at: DateTime<Utc>, percent: Option<f32>) {
        let oldest = at - CPU_WINDOW;
        self.samples
            .retain(|&(taken, _)| oldest <= taken && taken <= at);
        self.samples.push_back((at, percent));
    }

    /// `None` when the latest sample is `None` or there is none; else the
    /// mean of the available samples taken after `now - CPU_WINDOW`.
    pub fn mean(&self, now: DateTime<Utc>) -> Option<f64> {
        let (_, latest) = self.samples.back()?;
        if latest.is_none() {
            return None;
        }
        let after = now - CPU_WINDOW;
        let (sum, count) = self
            .samples
            .iter()
            .filter(|&&(taken, _)| taken > after)
            .filter_map(|&(_, percent)| percent)
            .fold((0.0, 0u32), |(sum, count), percent| {
                (sum + f64::from(percent), count + 1)
            });
        (count > 0).then(|| sum / f64::from(count))
    }
}

/// Counts samples, to read the disks less often than CPU and memory.
#[derive(Debug, Default)]
pub struct Cadence {
    samples: u64,
}

impl Cadence {
    /// True on the first call and then every [`DISKS_EVERY`]-th.
    pub fn disks_due(&mut self) -> bool {
        let due = self.samples.is_multiple_of(DISKS_EVERY);
        self.samples = self.samples.wrapping_add(1);
        due
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn t(rfc3339: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(rfc3339)
            .unwrap()
            .with_timezone(&Utc)
    }

    /// The design's moment: a Saturday afternoon, five hours behind UTC.
    fn now() -> DateTime<Utc> {
        t("2026-11-28T15:04:05Z")
    }

    fn secs(n: i64) -> TimeDelta {
        TimeDelta::seconds(n)
    }

    fn reading(
        window: &str,
        status: PlanStatus,
        seen_at: &str,
        resets_at: Option<&str>,
    ) -> PlanWindow {
        PlanWindow {
            program: AgentProgram::ClaudeCode,
            window: window.into(),
            status,
            utilization: None,
            resets_at: resets_at.map(t),
            seen_at: t(seen_at),
        }
    }

    fn reading_of(
        program: AgentProgram,
        window: &str,
        status: PlanStatus,
        seen_at: &str,
        resets_at: Option<&str>,
    ) -> PlanWindow {
        PlanWindow {
            program,
            ..reading(window, status, seen_at, resets_at)
        }
    }

    /// The one plan hold of a table that has at most one program's readings.
    fn plan_hold(plan: &[PlanWindow], now: DateTime<Utc>) -> Option<Hold> {
        let mut holds = plan_holds(plan, now);
        assert!(holds.len() <= 1, "one program's readings, one hold");
        holds.pop()
    }

    /// A period with `counted_tokens` used; the rules read only those and
    /// its end.
    fn usage(from: &str, to: &str, counted_tokens: u64) -> PeriodUsage {
        PeriodUsage {
            from: t(from),
            to: t(to),
            counted_tokens,
            input_tokens: 0,
            output_tokens: 0,
            cache_creation_tokens: 0,
            cache_read_tokens: 0,
            cost_usd: None,
            runs: 0,
        }
    }

    fn memory(available_bytes: u64) -> Option<MemoryReading> {
        Some(MemoryReading {
            available_bytes,
            total_bytes: 32 * GIB,
        })
    }

    fn disk(available_bytes: u64) -> Option<DiskReading> {
        Some(DiskReading {
            available_bytes,
            total_bytes: 1000 * GIB,
        })
    }

    /// Every limit on, with the design's numbers.
    fn every_limit() -> Limits {
        Limits {
            cpu_max_percent: Some(85),
            memory_min_free_gb: Some(4),
            disk_min_free_gb: Some(10),
            tokens_per_day: Some(5_000_000),
            tokens_per_week: Some(50_000_000),
            hold_on_plan_limit: true,
        }
    }

    /// Everything one check takes, owned, so a table changes one thing.
    struct Case {
        now: DateTime<Utc>,
        limits: Limits,
        cpu_mean: Option<f64>,
        memory: Option<MemoryReading>,
        home_disk: Option<DiskReading>,
        repo_disks: Vec<(RepoId, Option<DiskReading>)>,
        plan: Vec<PlanWindow>,
        day_used: u64,
        week_used: u64,
        last_start: Option<DateTime<Utc>>,
        started_at: DateTime<Utc>,
    }

    impl Case {
        /// No limit set, on a calm machine: CPU at 10 %, 16 of 32 GiB of
        /// memory and 500 of 1000 GiB of the home and of `repo`'s disk free;
        /// no plan reading, no usage, no start yet, the monitor up an hour.
        fn calm(repo: RepoId) -> Self {
            Case {
                now: now(),
                limits: Limits::default(),
                cpu_mean: Some(10.0),
                memory: memory(16 * GIB),
                home_disk: disk(500 * GIB),
                repo_disks: vec![(repo, disk(500 * GIB))],
                plan: Vec::new(),
                day_used: 0,
                week_used: 0,
                last_start: None,
                started_at: now() - TimeDelta::hours(1),
            }
        }

        /// The day and the week of `now()`, five hours behind UTC.
        fn day(&self) -> PeriodUsage {
            usage(
                "2026-11-28T05:00:00Z",
                "2026-11-29T05:00:00Z",
                self.day_used,
            )
        }

        fn week(&self) -> PeriodUsage {
            usage(
                "2026-11-23T05:00:00Z",
                "2026-11-30T05:00:00Z",
                self.week_used,
            )
        }

        fn holds(&self) -> Vec<Hold> {
            let (day, week) = (self.day(), self.week());
            holds(&Inputs {
                now: self.now,
                limits: &self.limits,
                machine: Readings {
                    cpu_mean: self.cpu_mean,
                    memory: self.memory,
                    home_disk: self.home_disk,
                    repo_disks: &self.repo_disks,
                },
                plan: &self.plan,
                day: &day,
                week: &week,
                last_start: self.last_start,
                started_at: self.started_at,
            })
        }
    }

    #[test]
    fn every_hold_in_the_designs_order() {
        let r = RepoId::new();
        let low = DiskReading {
            available_bytes: 8_804_682_957,
            total_bytes: 494_384_795_648,
        };
        let case = Case {
            now: now(),
            limits: every_limit(),
            cpu_mean: Some(91.3),
            memory: Some(MemoryReading {
                available_bytes: 3_328_599_654,
                total_bytes: 17_179_869_184,
            }),
            home_disk: Some(low),
            repo_disks: vec![(r, Some(low))],
            plan: vec![reading(
                "five_hour",
                PlanStatus::Rejected,
                "2026-11-28T14:52:00Z",
                Some("2026-11-28T17:40:00Z"),
            )],
            day_used: 5_100_000,
            week_used: 50_200_000,
            last_start: Some(now() - secs(20)),
            started_at: now() - TimeDelta::hours(1),
        };
        let expected = vec![
            Hold::Plan {
                program: AgentProgram::ClaudeCode,
                window: "five_hour".into(),
                resets_at: Some(t("2026-11-28T17:40:00Z")),
                until: t("2026-11-28T17:40:00Z"),
            },
            Hold::TokensWeek {
                used: 50_200_000,
                budget: 50_000_000,
                until: t("2026-11-30T05:00:00Z"),
            },
            Hold::TokensDay {
                used: 5_100_000,
                budget: 5_000_000,
                until: t("2026-11-29T05:00:00Z"),
            },
            Hold::Disk {
                repo_id: None,
                available_bytes: 8_804_682_957,
                min_free_gb: 10,
            },
            Hold::Memory {
                available_bytes: 3_328_599_654,
                min_free_gb: 4,
            },
            Hold::Cpu {
                percent: 91.3,
                max_percent: 85,
            },
            Hold::Spacing {
                until: t("2026-11-28T15:04:45Z"),
            },
            Hold::Disk {
                repo_id: Some(r),
                available_bytes: 8_804_682_957,
                min_free_gb: 10,
            },
        ];
        assert_eq!(case.holds(), expected);
        let gate = split(&case.holds());
        // The plan hold is its program's: it is in `programs`, not in `all`.
        assert_eq!(gate.all, expected[1..7]);
        assert_eq!(gate.programs, HashSet::from([AgentProgram::ClaudeCode]));
        assert_eq!(gate.repos, HashSet::from([r]));

        // The same inputs with every limit off: no hold at all.
        let off = Case {
            limits: Limits::default(),
            ..case
        };
        assert_eq!(off.holds(), []);
        assert_eq!(split(&off.holds()), StartGate::default());
    }

    #[test]
    fn with_every_limit_off_nothing_holds_whatever_the_readings() {
        let r = RepoId::new();
        let starved = Case {
            cpu_mean: Some(100.0),
            memory: memory(0),
            home_disk: disk(0),
            repo_disks: vec![(r, disk(0)), (RepoId::new(), None)],
            plan: vec![reading(
                "five_hour",
                PlanStatus::Rejected,
                "2026-11-28T15:04:00Z",
                Some("2026-11-28T17:40:00Z"),
            )],
            day_used: u64::MAX,
            week_used: u64::MAX,
            last_start: Some(now()),
            started_at: now(),
            ..Case::calm(r)
        };
        assert_eq!(starved.holds(), []);
        assert_eq!(split(&starved.holds()), StartGate::default());
    }

    #[test]
    fn a_limit_holds_only_past_its_number() {
        let r = RepoId::new();
        let base = || Case {
            limits: Limits {
                hold_on_plan_limit: false,
                ..every_limit()
            },
            ..Case::calm(r)
        };
        let day_to = t("2026-11-29T05:00:00Z");
        let week_to = t("2026-11-30T05:00:00Z");
        for (what, case, expected) in [
            ("nothing near a limit", base(), vec![]),
            (
                "memory exactly at the floor",
                Case {
                    memory: memory(4 * GIB),
                    ..base()
                },
                vec![],
            ),
            (
                "memory a byte under the floor",
                Case {
                    memory: memory(4 * GIB - 1),
                    ..base()
                },
                vec![Hold::Memory {
                    available_bytes: 4 * GIB - 1,
                    min_free_gb: 4,
                }],
            ),
            (
                "the home's disk exactly at the floor",
                Case {
                    home_disk: disk(10 * GIB),
                    ..base()
                },
                vec![],
            ),
            (
                "the home's disk a byte under the floor",
                Case {
                    home_disk: disk(10 * GIB - 1),
                    ..base()
                },
                vec![Hold::Disk {
                    repo_id: None,
                    available_bytes: 10 * GIB - 1,
                    min_free_gb: 10,
                }],
            ),
            (
                "a repository's disk exactly at the floor",
                Case {
                    repo_disks: vec![(r, disk(10 * GIB))],
                    ..base()
                },
                vec![],
            ),
            (
                "a repository's disk a byte under the floor",
                Case {
                    repo_disks: vec![(r, disk(10 * GIB - 1))],
                    ..base()
                },
                vec![Hold::Disk {
                    repo_id: Some(r),
                    available_bytes: 10 * GIB - 1,
                    min_free_gb: 10,
                }],
            ),
            (
                "the CPU mean exactly at the limit",
                Case {
                    cpu_mean: Some(85.0),
                    ..base()
                },
                vec![],
            ),
            (
                "the CPU mean just above the limit",
                Case {
                    cpu_mean: Some(85.1),
                    ..base()
                },
                vec![Hold::Cpu {
                    percent: 85.1,
                    max_percent: 85,
                }],
            ),
            (
                "the day's budget reached",
                Case {
                    day_used: 5_000_000,
                    ..base()
                },
                vec![Hold::TokensDay {
                    used: 5_000_000,
                    budget: 5_000_000,
                    until: day_to,
                }],
            ),
            (
                "the day's budget a token short",
                Case {
                    day_used: 4_999_999,
                    ..base()
                },
                vec![],
            ),
            (
                "the week's budget reached",
                Case {
                    week_used: 50_000_000,
                    ..base()
                },
                vec![Hold::TokensWeek {
                    used: 50_000_000,
                    budget: 50_000_000,
                    until: week_to,
                }],
            ),
            (
                "the week's budget a token short",
                Case {
                    week_used: 49_999_999,
                    ..base()
                },
                vec![],
            ),
        ] {
            assert_eq!(case.holds(), expected, "{what}");
        }
    }

    #[test]
    fn a_reading_that_is_not_available_holds_nothing() {
        let case = Case {
            limits: Limits {
                cpu_max_percent: Some(85),
                memory_min_free_gb: Some(4),
                disk_min_free_gb: Some(10),
                ..Default::default()
            },
            cpu_mean: None,
            memory: None,
            home_disk: None,
            repo_disks: vec![(RepoId::new(), None)],
            last_start: None,
            ..Case::calm(RepoId::new())
        };
        assert_eq!(case.holds(), []);
    }

    #[test]
    fn the_newest_plan_reading_decides() {
        use PlanStatus::{Allowed, AllowedWarning, Rejected};
        let five_hour_rejected =
            |seen: &str| reading("five_hour", Rejected, seen, Some("2026-11-28T17:40:00Z"));
        let held = Some(Hold::Plan {
            program: AgentProgram::ClaudeCode,
            window: "five_hour".into(),
            resets_at: Some(t("2026-11-28T17:40:00Z")),
            until: t("2026-11-28T17:40:00Z"),
        });
        let rejected_last = vec![
            reading("seven_day", Allowed, "2026-11-28T14:00:00Z", None),
            five_hour_rejected("2026-11-28T14:10:00Z"),
        ];
        for (what, plan, at, expected) in [
            ("no reading", vec![], now(), None),
            (
                "a newer allowed reading ends a rejected one",
                vec![
                    five_hour_rejected("2026-11-28T14:00:00Z"),
                    reading("seven_day", Allowed, "2026-11-28T14:10:00Z", None),
                ],
                now(),
                None,
            ),
            (
                "allowed and allowed_warning hold nothing",
                vec![
                    reading("five_hour", Allowed, "2026-11-28T14:00:00Z", None),
                    reading(
                        "seven_day",
                        AllowedWarning,
                        "2026-11-28T14:10:00Z",
                        Some("2026-12-01T09:00:00Z"),
                    ),
                ],
                now(),
                None,
            ),
            (
                "the newest rejected, a second before its reset",
                rejected_last.clone(),
                t("2026-11-28T17:39:59Z"),
                held.clone(),
            ),
            (
                "the newest rejected, at its reset",
                rejected_last,
                t("2026-11-28T17:40:00Z"),
                None,
            ),
            (
                "equal times, the allowed one later in the list",
                vec![
                    five_hour_rejected("2026-11-28T14:10:00Z"),
                    reading("seven_day", Allowed, "2026-11-28T14:10:00Z", None),
                ],
                now(),
                None,
            ),
            (
                "equal times, the rejected one later in the list",
                vec![
                    reading("seven_day", Allowed, "2026-11-28T14:10:00Z", None),
                    five_hour_rejected("2026-11-28T14:10:00Z"),
                ],
                now(),
                held.clone(),
            ),
            (
                "the newest by its time, wherever it is in the list",
                vec![
                    five_hour_rejected("2026-11-28T14:10:00Z"),
                    reading("seven_day", Allowed, "2026-11-28T14:00:00Z", None),
                ],
                now(),
                held,
            ),
        ] {
            assert_eq!(plan_hold(&plan, at), expected, "{what}");
        }
    }

    #[test]
    fn each_program_has_its_own_plan_hold() {
        use AgentProgram::{ClaudeCode, Codex};
        use PlanStatus::{Allowed, Rejected};
        let reset = "2026-11-28T17:40:00Z";
        let held = |program| Hold::Plan {
            program,
            window: "five_hour".into(),
            resets_at: Some(t(reset)),
            until: t(reset),
        };
        let rejected =
            |program, seen| reading_of(program, "five_hour", Rejected, seen, Some(reset));
        let allowed = |program, seen| reading_of(program, "five_hour", Allowed, seen, None);

        // One program rejected, another allowed: one hold, the rejected one's.
        let plan = vec![
            rejected(ClaudeCode, "2026-11-28T14:10:00Z"),
            allowed(Codex, "2026-11-28T14:20:00Z"),
        ];
        assert_eq!(plan_holds(&plan, now()), [held(ClaudeCode)]);

        // Both rejected: two holds, in the order of `AgentProgram::ALL`,
        // whatever the order of the readings.
        let plan = vec![
            rejected(Codex, "2026-11-28T14:10:00Z"),
            rejected(ClaudeCode, "2026-11-28T14:20:00Z"),
        ];
        assert_eq!(plan_holds(&plan, now()), [held(ClaudeCode), held(Codex)]);

        // The newest reading of a program decides for that program only: a
        // newer allowed reading of Codex ends Codex's hold, not Claude Code's.
        let plan = vec![
            rejected(ClaudeCode, "2026-11-28T14:00:00Z"),
            rejected(Codex, "2026-11-28T14:05:00Z"),
            allowed(Codex, "2026-11-28T14:30:00Z"),
        ];
        assert_eq!(plan_holds(&plan, now()), [held(ClaudeCode)]);

        // A program's rejected reading is not ended by another program's
        // newer one, and nothing holds from the end on.
        let plan = vec![
            rejected(ClaudeCode, "2026-11-28T14:00:00Z"),
            allowed(Codex, "2026-11-28T14:59:00Z"),
        ];
        assert_eq!(plan_holds(&plan, t("2026-11-28T17:40:00Z")), []);
        assert_eq!(plan_holds(&[], now()), []);
    }

    #[test]
    fn a_plan_hold_keeps_its_reset_rule() {
        use AgentProgram::{ClaudeCode, Codex};
        let seen = t("2026-11-28T14:52:00Z");
        let rejected = |program, resets_at| PlanWindow {
            program,
            window: "five_hour".into(),
            status: PlanStatus::Rejected,
            utilization: None,
            resets_at,
            seen_at: seen,
        };
        // Claude Code's reset is believed; Codex's is not (30 days ahead), so
        // its hold ends PLAN_RETRY_AFTER after its reading.
        let plan = vec![
            rejected(ClaudeCode, Some(seen + TimeDelta::hours(3))),
            rejected(Codex, Some(seen + TimeDelta::days(30))),
        ];
        let holds = plan_holds(&plan, now());
        assert_eq!(
            holds,
            [
                Hold::Plan {
                    program: ClaudeCode,
                    window: "five_hour".into(),
                    resets_at: Some(seen + TimeDelta::hours(3)),
                    until: seen + TimeDelta::hours(3),
                },
                Hold::Plan {
                    program: Codex,
                    window: "five_hour".into(),
                    resets_at: None,
                    until: seen + PLAN_RETRY_AFTER,
                },
            ]
        );
        // Thirty minutes after the reading only Claude Code's hold stands.
        let later = plan_holds(&plan, seen + PLAN_RETRY_AFTER);
        assert_eq!(later, holds[..1]);
    }

    #[test]
    fn the_gate_names_the_held_programs() {
        let plan_hold = Hold::Plan {
            program: AgentProgram::ClaudeCode,
            window: "five_hour".into(),
            resets_at: None,
            until: t("2026-11-28T17:40:00Z"),
        };
        let gate = split(std::slice::from_ref(&plan_hold));
        assert_eq!(
            gate.programs,
            HashSet::from([AgentProgram::ClaudeCode]),
            "the plan hold names its program"
        );
        assert!(gate.all.is_empty(), "and holds no intent of another");
        assert!(gate.repos.is_empty());

        // A hold of the machine still holds every intent.
        let cpu = Hold::Cpu {
            percent: 91.3,
            max_percent: 85,
        };
        let gate = split(&[plan_hold, cpu.clone()]);
        assert_eq!(gate.all, [cpu]);
        assert_eq!(gate.programs, HashSet::from([AgentProgram::ClaudeCode]));

        // Two programs' plan holds name both.
        let plan = vec![
            reading_of(
                AgentProgram::Codex,
                "five_hour",
                PlanStatus::Rejected,
                "2026-11-28T14:10:00Z",
                Some("2026-11-28T17:40:00Z"),
            ),
            reading(
                "five_hour",
                PlanStatus::Rejected,
                "2026-11-28T14:20:00Z",
                Some("2026-11-28T17:40:00Z"),
            ),
        ];
        assert_eq!(
            split(&plan_holds(&plan, now())).programs,
            HashSet::from([AgentProgram::ClaudeCode, AgentProgram::Codex])
        );
    }

    #[test]
    fn shown_plan_is_sorted_by_program_then_window() {
        use AgentProgram::{ClaudeCode, Codex};
        use PlanStatus::Allowed;
        let read =
            |program, window| reading_of(program, window, Allowed, "2026-11-28T14:00:00Z", None);
        let plan = vec![
            read(Codex, "five_hour"),
            read(ClaudeCode, "seven_day"),
            read(Codex, "weekly"),
            read(ClaudeCode, "five_hour"),
        ];
        let shown: Vec<(AgentProgram, String)> = shown_plan(&plan, now())
            .into_iter()
            .map(|w| (w.program, w.window))
            .collect();
        assert_eq!(
            shown,
            [
                (ClaudeCode, "five_hour".to_owned()),
                (ClaudeCode, "seven_day".to_owned()),
                (Codex, "five_hour".to_owned()),
                (Codex, "weekly".to_owned()),
            ]
        );
    }

    #[test]
    fn an_unbelievable_reset_holds_thirty_minutes() {
        let seen = t("2026-11-28T14:52:00Z");
        let rejected = |resets_at: Option<DateTime<Utc>>| {
            vec![PlanWindow {
                program: AgentProgram::ClaudeCode,
                window: "five_hour".into(),
                status: PlanStatus::Rejected,
                utilization: None,
                resets_at,
                seen_at: seen,
            }]
        };
        let retry = Some(Hold::Plan {
            program: AgentProgram::ClaudeCode,
            window: "five_hour".into(),
            resets_at: None,
            until: t("2026-11-28T15:22:00Z"),
        });
        for reset in [
            None,
            Some(seen),
            Some(seen - TimeDelta::hours(1)),
            Some(seen + TimeDelta::days(8) + secs(1)),
            Some(seen + TimeDelta::days(30)),
        ] {
            let plan = rejected(reset);
            assert_eq!(plan_hold(&plan, now()), retry, "{reset:?}");
            assert_eq!(
                plan_hold(&plan, t("2026-11-28T15:21:59Z")),
                retry,
                "{reset:?}"
            );
            assert_eq!(
                plan_hold(&plan, t("2026-11-28T15:22:00Z")),
                None,
                "{reset:?}"
            );
        }

        // Eight days exactly is believed, and holds until then.
        let reset = seen + TimeDelta::days(8);
        let plan = rejected(Some(reset));
        assert_eq!(
            plan_hold(&plan, reset - secs(1)),
            Some(Hold::Plan {
                program: AgentProgram::ClaudeCode,
                window: "five_hour".into(),
                resets_at: Some(reset),
                until: reset,
            })
        );
        assert_eq!(plan_hold(&plan, reset), None);
    }

    #[test]
    fn a_reset_is_believed_only_after_the_reading_and_within_eight_days() {
        let seen: DateTime<Utc> = "2026-12-03T10:00:00Z".parse().unwrap();
        let after = |d: TimeDelta| Some(seen + d);
        assert_eq!(believed_reset_at(None, seen), None);
        assert_eq!(believed_reset_at(Some(seen), seen), None);
        assert_eq!(believed_reset_at(after(TimeDelta::minutes(-1)), seen), None);
        assert_eq!(
            believed_reset_at(after(TimeDelta::minutes(1)), seen),
            after(TimeDelta::minutes(1))
        );
        assert_eq!(
            believed_reset_at(after(PLAN_RESET_MAX), seen),
            after(PLAN_RESET_MAX)
        );
        assert_eq!(
            believed_reset_at(after(PLAN_RESET_MAX + TimeDelta::seconds(1)), seen),
            None
        );
    }

    #[test]
    fn a_plan_reading_is_shown_until_its_believed_reset_or_for_eight_days() {
        use PlanStatus::{Allowed, AllowedWarning, Rejected};
        // As the store gives them, the oldest first.
        let plan = vec![
            // A reset 30 days ahead is not believed: shown 8 days, not 30.
            reading(
                "far_and_old",
                Rejected,
                "2026-11-19T15:04:05Z",
                Some("2026-12-19T15:04:05Z"),
            ),
            reading("unknown", Allowed, "2026-11-20T15:04:05Z", None),
            reading(
                "seven_day_opus",
                AllowedWarning,
                "2026-11-20T15:04:06Z",
                None,
            ),
            reading(
                "far_reset",
                Rejected,
                "2026-11-27T15:04:05Z",
                Some("2026-12-27T15:04:05Z"),
            ),
            reading(
                "seven_day",
                Allowed,
                "2026-11-28T09:00:00Z",
                Some("2026-12-01T09:00:00Z"),
            ),
            reading(
                "opus",
                Rejected,
                "2026-11-28T10:00:00Z",
                Some("2026-11-28T15:04:05Z"),
            ),
            reading(
                "sonnet",
                Rejected,
                "2026-11-28T10:30:00Z",
                Some("2026-11-28T15:00:00Z"),
            ),
            reading(
                "five_hour",
                AllowedWarning,
                "2026-11-28T14:52:00Z",
                Some("2026-11-28T17:40:00Z"),
            ),
            // A reset before the reading is not believed: it has passed, yet
            // the reading is shown.
            reading(
                "past_reset",
                Rejected,
                "2026-11-28T15:00:00Z",
                Some("2026-11-28T14:00:00Z"),
            ),
            // A reset at the reading itself, the same.
            reading(
                "reset_at_reading",
                Rejected,
                "2026-11-28T15:01:00Z",
                Some("2026-11-28T15:01:00Z"),
            ),
        ];
        let shown = shown_plan(&plan, now());
        let names: Vec<&str> = shown.iter().map(|w| w.window.as_str()).collect();
        assert_eq!(
            names,
            [
                "far_reset",
                "five_hour",
                "past_reset",
                "reset_at_reading",
                "seven_day",
                "seven_day_opus"
            ]
        );
        assert_eq!(shown[1], plan[7]);
        assert_eq!(shown_plan(&[], now()), []);
    }

    #[test]
    fn a_plan_hold_names_a_window_the_status_shows() {
        let seen = t("2026-11-28T14:52:00Z");
        let mut held = 0;
        for reset in [
            None,
            Some(seen),
            Some(seen - TimeDelta::hours(1)),
            Some(seen + TimeDelta::hours(3)),
            Some(seen + TimeDelta::days(8)),
            Some(seen + TimeDelta::days(8) + secs(1)),
            Some(seen + TimeDelta::days(30)),
        ] {
            // Both programs' readings at once: each hold names a window of
            // its own program that the status shows.
            let plan: Vec<PlanWindow> = [AgentProgram::ClaudeCode, AgentProgram::Codex]
                .into_iter()
                .map(|program| PlanWindow {
                    program,
                    window: "five_hour".into(),
                    status: PlanStatus::Rejected,
                    utilization: None,
                    resets_at: reset,
                    seen_at: seen,
                })
                .collect();
            for at in [
                seen,
                seen + TimeDelta::minutes(29),
                seen + TimeDelta::minutes(31),
                seen + TimeDelta::hours(3) - secs(1),
                seen + TimeDelta::days(8) - secs(1),
            ] {
                for hold in plan_holds(&plan, at) {
                    let Hold::Plan {
                        program, window, ..
                    } = hold
                    else {
                        panic!("a plan hold is a Hold::Plan");
                    };
                    held += 1;
                    let shown = shown_plan(&plan, at);
                    assert!(
                        shown
                            .iter()
                            .any(|w| w.program == program && w.window == window),
                        "reset {reset:?}, at {at}: held by a window not shown"
                    );
                }
            }
        }
        assert!(held > 20, "the table holds often enough to mean something");
    }

    #[test]
    fn spacing_follows_the_machine_limits_and_the_plan_hold_only() {
        let r = RepoId::new();
        let with = |limits: Limits, last_start: Option<i64>, started_ago: i64| Case {
            limits,
            last_start: last_start.map(|ago| now() - secs(ago)),
            started_at: now() - secs(started_ago),
            ..Case::calm(r)
        };
        let memory_floor = Limits {
            memory_min_free_gb: Some(4),
            ..Default::default()
        };
        let disk_floor = Limits {
            disk_min_free_gb: Some(10),
            ..Default::default()
        };
        let cpu_limit = Limits {
            cpu_max_percent: Some(85),
            ..Default::default()
        };
        let budgets = Limits {
            tokens_per_day: Some(5_000_000),
            tokens_per_week: Some(50_000_000),
            ..Default::default()
        };
        let plan_hold_on = Limits {
            hold_on_plan_limit: true,
            ..Default::default()
        };
        let spaced = |until: DateTime<Utc>| vec![Hold::Spacing { until }];
        for (what, case, expected) in [
            (
                "a memory floor, a start 59 s ago",
                with(memory_floor.clone(), Some(59), 3600),
                spaced(now() + secs(1)),
            ),
            (
                "a memory floor, a start 60 s ago",
                with(memory_floor.clone(), Some(60), 3600),
                vec![],
            ),
            (
                "a disk floor, a start 1 s ago",
                with(disk_floor, Some(1), 3600),
                spaced(now() + secs(59)),
            ),
            (
                "the plan hold with no rejected reading, a start 1 s ago",
                with(plan_hold_on, Some(1), 3600),
                spaced(now() + secs(59)),
            ),
            (
                "only a day's budget, a start 1 s ago",
                with(
                    Limits {
                        tokens_per_day: Some(5_000_000),
                        ..Default::default()
                    },
                    Some(1),
                    3600,
                ),
                vec![],
            ),
            (
                "both budgets, a start now",
                with(budgets, Some(0), 0),
                vec![],
            ),
            (
                "a CPU limit, no start, the monitor up 10 s",
                with(cpu_limit.clone(), None, 10),
                spaced(now() + secs(50)),
            ),
            (
                "a CPU limit, no start, the monitor up 60 s",
                with(cpu_limit.clone(), None, 60),
                vec![],
            ),
            (
                "a CPU limit, the start later than the monitor's",
                with(cpu_limit.clone(), Some(30), 50),
                spaced(now() + secs(30)),
            ),
            (
                "a CPU limit, the monitor's start later than the last",
                with(cpu_limit, Some(50), 30),
                spaced(now() + secs(30)),
            ),
            (
                "a memory floor, no start, the monitor up 10 s",
                with(memory_floor, None, 10),
                vec![],
            ),
            (
                "no limit, a start now, the monitor up 0 s",
                with(Limits::default(), Some(0), 0),
                vec![],
            ),
        ] {
            assert_eq!(case.holds(), expected, "{what}");
        }
    }

    #[test]
    fn cpu_is_the_mean_of_the_last_minute() {
        // Twelve samples 5 s apart, the last taken now.
        let at = |i: i64| now() - secs(55 - 5 * i);

        let mut window = CpuWindow::default();
        assert_eq!(window.mean(now()), None, "no sample yet");
        for i in 0..11 {
            window.push(at(i), Some(50.0));
        }
        window.push(at(11), Some(100.0));
        assert_eq!(window.mean(now()), Some(650.0 / 12.0));
        // Thirty seconds on, only the six samples of the last minute count.
        assert_eq!(window.mean(now() + secs(30)), Some(350.0 / 6.0));

        let mut window = CpuWindow::default();
        for i in 0..12 {
            window.push(at(i), Some(95.0));
        }
        assert_eq!(window.mean(now()), Some(95.0));

        // A sample taken 60 s or more before now is left out.
        let mut window = CpuWindow::default();
        window.push(now() - secs(61), Some(100.0));
        window.push(now() - secs(60), Some(100.0));
        window.push(now() - secs(59), Some(40.0));
        window.push(now(), Some(60.0));
        assert_eq!(window.mean(now()), Some(50.0));

        // Earlier samples that are not available are skipped in the mean.
        let mut window = CpuWindow::default();
        window.push(now() - secs(10), Some(80.0));
        window.push(now() - secs(5), None);
        window.push(now(), Some(40.0));
        assert_eq!(window.mean(now()), Some(60.0));

        // The latest sample not available: the mean is not either.
        window.push(now() + secs(5), None);
        assert_eq!(window.mean(now() + secs(5)), None);

        // The latest sample older than the window: nothing to judge on.
        let mut window = CpuWindow::default();
        window.push(now() - secs(61), Some(50.0));
        assert_eq!(window.mean(now()), None);
    }

    #[test]
    fn after_the_clock_steps_back_cpu_is_the_mean_of_the_minute_before_the_new_time() {
        // A busy minute, then the clock goes back an hour: the busy samples
        // are not in the minute before the new time.
        let mut window = CpuWindow::default();
        for i in 0..12 {
            window.push(now() - secs(55 - 5 * i), Some(100.0));
        }
        let back = now() - TimeDelta::hours(1);
        window.push(back, Some(10.0));
        assert_eq!(window.mean(back), Some(10.0));
        assert_eq!(window.mean(back + secs(5)), Some(10.0));

        // A step back shorter than the window keeps the samples up to the
        // new time, and those taken at it.
        let mut window = CpuWindow::default();
        window.push(now() - secs(10), Some(80.0));
        window.push(now() - secs(5), Some(50.0));
        window.push(now(), Some(40.0));
        window.push(now() - secs(5), Some(20.0));
        assert_eq!(window.mean(now() - secs(5)), Some(50.0));
    }

    #[test]
    fn disks_are_read_on_the_first_sample_and_every_sixth() {
        let mut c = Cadence::default();
        let due: Vec<u32> = (1..=13).filter(|_| c.disks_due()).collect();
        assert_eq!(due, [1, 7, 13]);
    }
}
