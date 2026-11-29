//! The texts of the limits: every number and sentence Settings, the status
//! bar and a queued intent show about them, derived without GPUI so it can
//! be unit-tested.
//!
//! A reading that is not known is said to be so, or left out of its line; it
//! never reads as zero. A time reads in the zone of the `now` it is given.

use chrono::{DateTime, FixedOffset, NaiveTime, Utc};
use smithagents_core::ids::RepoId;
use smithagents_core::intent::IntentState;
use smithagents_core::limits::{
    Hold, Limits, LimitsStatus, MachineStatus, PeriodUsage, PlanStatus, PlanWindow, GIB,
};

use crate::intent_vm::age_text;
use crate::model::{Connection, ShellModel};

// ---- Settings ----------------------------------------------------------------

/// The caption of the limits, under "Agents working at once".
pub const LIMITS_CAPTION: &str = "Hold the queue while";

/// The help line under the limits.
pub const LIMITS_HELP: &str = "Limits hold queued intents only. A turn that is running is never \
     stopped, and agents you start yourself never wait. CPU use is averaged over the last \
     minute. With a machine limit or the plan limit on, queued intents start at least a minute \
     apart.";

/// The help line of the token budgets.
pub const BUDGETS_HELP: &str = "Counts input, output and cache-write tokens of every turn and \
     polish run. Cache reads are not counted. A day starts at midnight and a week on Monday, by \
     the clock of the machine the daemon runs on.";

/// The caption of the block that shows what the daemon measures now.
pub const NOW_CAPTION: &str = "Now";

/// The `Now` block's line for the plan before any turn reported a window.
pub const PLAN_NOT_KNOWN: &str = "Plan usage: not known yet. The agent reports it with each turn.";

/// The CPU limits offered, in percent.
pub const CPU_CHOICES: [u64; 6] = [50, 60, 70, 80, 90, 95];

/// The free memory limits offered, in GB.
pub const MEMORY_CHOICES: [u64; 6] = [1, 2, 4, 8, 16, 32];

/// The free disk space limits offered, in GB.
pub const DISK_CHOICES: [u64; 7] = [1, 2, 5, 10, 20, 50, 100];

/// The token budgets offered, for a day and for a week.
pub const TOKEN_CHOICES: [u64; 12] = [
    1_000_000,
    2_000_000,
    5_000_000,
    10_000_000,
    20_000_000,
    50_000_000,
    100_000_000,
    200_000_000,
    500_000_000,
    1_000_000_000,
    2_000_000_000,
    5_000_000_000,
];

/// The plan's one value after "Off": on.
const PLAN_ON: [u64; 1] = [1];

/// One of the six limits Settings offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitField {
    Cpu,
    Memory,
    Disk,
    TokensDay,
    TokensWeek,
    Plan,
}

impl LimitField {
    /// Every limit, in the order Settings shows them.
    pub const ALL: [LimitField; 6] = [
        LimitField::Cpu,
        LimitField::Memory,
        LimitField::Disk,
        LimitField::TokensDay,
        LimitField::TokensWeek,
        LimitField::Plan,
    ];

    /// The control's caption.
    pub fn label(self) -> &'static str {
        match self {
            LimitField::Cpu => "CPU use is above",
            LimitField::Memory => "Free memory is below",
            LimitField::Disk => "Free disk space is below",
            LimitField::TokensDay => "Tokens used today reach",
            LimitField::TokensWeek => "Tokens used this week reach",
            LimitField::Plan => "The plan's limit is reached",
        }
    }

    /// Element id stem: "limit-cpu", "limit-memory", "limit-disk",
    /// "limit-tokens-day", "limit-tokens-week", "limit-plan".
    pub fn id(self) -> &'static str {
        match self {
            LimitField::Cpu => "limit-cpu",
            LimitField::Memory => "limit-memory",
            LimitField::Disk => "limit-disk",
            LimitField::TokensDay => "limit-tokens-day",
            LimitField::TokensWeek => "limit-tokens-week",
            LimitField::Plan => "limit-plan",
        }
    }

    /// The values offered after "Off"; the plan's is `[1]`, meaning On.
    pub fn offered(self) -> &'static [u64] {
        match self {
            LimitField::Cpu => &CPU_CHOICES,
            LimitField::Memory => &MEMORY_CHOICES,
            LimitField::Disk => &DISK_CHOICES,
            LimitField::TokensDay | LimitField::TokensWeek => &TOKEN_CHOICES,
            LimitField::Plan => &PLAN_ON,
        }
    }

    /// The value `limits` holds (`None`: off; the plan: `Some(1)` when on).
    pub fn value(self, limits: &Limits) -> Option<u64> {
        match self {
            LimitField::Cpu => limits.cpu_max_percent.map(u64::from),
            LimitField::Memory => limits.memory_min_free_gb.map(u64::from),
            LimitField::Disk => limits.disk_min_free_gb.map(u64::from),
            LimitField::TokensDay => limits.tokens_per_day,
            LimitField::TokensWeek => limits.tokens_per_week,
            LimitField::Plan => limits.hold_on_plan_limit.then_some(1),
        }
    }

    /// `limits` with this field set to `value`, every other field as it was.
    /// A value too large for its field is set to the largest the field
    /// holds, which the daemon refuses as out of range; the plan is on for
    /// any value.
    pub fn with(self, limits: &Limits, value: Option<u64>) -> Limits {
        let mut limits = limits.clone();
        match self {
            LimitField::Cpu => {
                limits.cpu_max_percent = value.map(|v| u8::try_from(v).unwrap_or(u8::MAX));
            }
            LimitField::Memory => {
                limits.memory_min_free_gb = value.map(|v| u32::try_from(v).unwrap_or(u32::MAX));
            }
            LimitField::Disk => {
                limits.disk_min_free_gb = value.map(|v| u32::try_from(v).unwrap_or(u32::MAX));
            }
            LimitField::TokensDay => limits.tokens_per_day = value,
            LimitField::TokensWeek => limits.tokens_per_week = value,
            LimitField::Plan => limits.hold_on_plan_limit = value.is_some(),
        }
        limits
    }

    /// "Off", "85%", "4 GB", "5M", "On".
    pub fn value_label(self, value: Option<u64>) -> String {
        let Some(value) = value else {
            return "Off".to_owned();
        };
        match self {
            LimitField::Cpu => format!("{value}%"),
            LimitField::Memory | LimitField::Disk => format!("{value} GB"),
            LimitField::TokensDay | LimitField::TokensWeek => tokens_text(value),
            LimitField::Plan => "On".to_owned(),
        }
    }
}

// ---- Numbers -----------------------------------------------------------------

/// Bytes in GB of 2^30: one decimal under 10 GB, a trailing ".0" dropped,
/// and whole GB from 10 up: "6.1 GB", "16 GB", "120 GB".
pub fn gb_text(bytes: u64) -> String {
    let (bytes, gib) = (u128::from(bytes), u128::from(GIB));
    let tenths = rounded_div(bytes * 10, gib);
    if tenths < 100 {
        format!("{} GB", one_decimal(tenths))
    } else {
        format!("{} GB", rounded_div(bytes, gib))
    }
}

/// A count of tokens with one decimal of K, M or B, a trailing ".0" dropped
/// ("22.7K", "3.2M", "5B"); one that rounds to 1000 of a unit takes the next
/// ("1M", not "1000K"). Below 1000 as it is.
pub fn tokens_text(tokens: u64) -> String {
    const UNITS: [(u128, &str); 3] = [(1_000, "K"), (1_000_000, "M"), (1_000_000_000, "B")];
    if tokens < 1_000 {
        return tokens.to_string();
    }
    let tenths_of = |unit: u128| rounded_div(u128::from(tokens) * 10, unit);
    let (unit, suffix) = UNITS
        .into_iter()
        .find(|&(unit, _)| tenths_of(unit) < 10_000)
        .unwrap_or(UNITS[UNITS.len() - 1]);
    format!("{}{suffix}", one_decimal(tenths_of(unit)))
}

/// A cost in dollars, with two decimals: "$41.20".
pub fn cost_text(usd: f64) -> String {
    format!("${usd:.2}")
}

/// A share in percent, rounded to a whole one: "91%".
pub fn percent_text(percent: f64) -> String {
    format!("{}%", percent.round())
}

/// `n / d`, rounded to the nearest whole number, halves up.
fn rounded_div(n: u128, d: u128) -> u128 {
    (n + d / 2) / d
}

/// A count of tenths with one decimal, a trailing ".0" dropped: "6.1", "16".
fn one_decimal(tenths: u128) -> String {
    match tenths % 10 {
        0 => (tenths / 10).to_string(),
        tenth => format!("{}.{tenth}", tenths / 10),
    }
}

/// "1 run", "57 runs".
fn runs_text(runs: u64) -> String {
    match runs {
        1 => "1 run".to_owned(),
        n => format!("{n} runs"),
    }
}

// ---- Times -------------------------------------------------------------------

/// `at` in `now`'s zone: "12:40 PM" up to and including the midnight that
/// ends `now`'s day, "Nov 30 at 12:00 AM" after it.
pub fn moment_text(at: DateTime<Utc>, now: DateTime<FixedOffset>) -> String {
    let local = at.with_timezone(now.offset());
    let time = local.format("%-I:%M %p");
    if by_tonight(at, now) {
        time.to_string()
    } else {
        format!("{} at {time}", local.format("%b %-d"))
    }
}

/// "at 12:40 PM", or "on Nov 30 at 12:00 AM", as [`moment_text`] reads `at`.
pub fn at_text(at: DateTime<Utc>, now: DateTime<FixedOffset>) -> String {
    let preposition = if by_tonight(at, now) { "at" } else { "on" };
    format!("{preposition} {}", moment_text(at, now))
}

/// Whether `at` is no later than the midnight that ends `now`'s day, in
/// `now`'s zone.
fn by_tonight(at: DateTime<Utc>, now: DateTime<FixedOffset>) -> bool {
    let local = at.with_timezone(now.offset()).naive_local();
    now.date_naive()
        .succ_opt()
        .is_none_or(|tomorrow| local <= tomorrow.and_time(NaiveTime::MIN))
}

/// When a plan reading was read: "read just now" under a minute, else
/// "read 12m ago", "read 3h ago" or "read 2d ago".
fn read_text(seen_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    if (now - seen_at).num_seconds() < 60 {
        "read just now".to_owned()
    } else {
        format!("read {} ago", age_text(seen_at, now))
    }
}

// ---- The `Now` block ---------------------------------------------------------

/// The name of a plan window: "5-hour window", "Extra usage"; a name the app
/// does not know as written, with spaces for `_`.
pub fn window_name(window: &str) -> String {
    match window {
        "five_hour" => "5-hour window".to_owned(),
        "seven_day" => "7-day window".to_owned(),
        "seven_day_opus" => "7-day Opus window".to_owned(),
        "seven_day_sonnet" => "7-day Sonnet window".to_owned(),
        "overage" => "Extra usage".to_owned(),
        "unknown" => "Plan".to_owned(),
        other => other.replace('_', " "),
    }
}

/// One line of the `Now` block, with its element id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowLine {
    pub id: String,
    pub text: String,
}

fn now_line(id: impl Into<String>, text: impl Into<String>) -> NowLine {
    NowLine {
        id: id.into(),
        text: text.into(),
    }
}

/// The `Now` block, in order: CPU, memory, disk, today, this week, then one
/// line per plan window (or [`PLAN_NOT_KNOWN`]). Ids: "limits-now-cpu",
/// "-memory", "-disk", "-day", "-week", "limits-now-plan-<window>" (or
/// "limits-now-plan").
///
/// A machine reading that is not available says so; the disk is the least
/// free of those with a reading. `limits` gives the budgets the periods are
/// read against.
pub fn now_lines(
    status: &LimitsStatus,
    limits: &Limits,
    now: DateTime<FixedOffset>,
) -> Vec<NowLine> {
    let machine = &status.machine;
    let cpu = match machine.cpu_percent {
        Some(percent) => format!("CPU {} over the last minute", percent_text(percent)),
        None => not_read_text("CPU use"),
    };
    let memory = match machine.memory {
        Some(memory) => format!(
            "Memory {} free of {}",
            gb_text(memory.available_bytes),
            gb_text(memory.total_bytes)
        ),
        None => not_read_text("Memory"),
    };
    let disk = match least_free_disk(machine) {
        Some(bytes) => format!("Disk {} free", gb_text(bytes)),
        None => not_read_text("Disk space"),
    };
    let mut lines = vec![
        now_line("limits-now-cpu", cpu),
        now_line("limits-now-memory", memory),
        now_line("limits-now-disk", disk),
        now_line(
            "limits-now-day",
            period_text("Today", &status.usage.day, limits.tokens_per_day),
        ),
        now_line(
            "limits-now-week",
            period_text("This week", &status.usage.week, limits.tokens_per_week),
        ),
    ];
    if status.plan.is_empty() {
        lines.push(now_line("limits-now-plan", PLAN_NOT_KNOWN));
    }
    lines.extend(status.plan.iter().map(|window| {
        now_line(
            format!("limits-now-plan-{}", window.window),
            window_text(window, now),
        )
    }));
    lines
}

/// "CPU use cannot be read on this machine, so its limit is not applied."
fn not_read_text(what: &str) -> String {
    format!("{what} cannot be read on this machine, so its limit is not applied.")
}

/// The free bytes of the disk with the least, of those with a reading.
fn least_free_disk(machine: &MachineStatus) -> Option<u64> {
    machine
        .disks
        .iter()
        .filter_map(|disk| disk.available_bytes)
        .min()
}

/// "Today: 3.2M of 5M tokens, est. $41.20, 57 runs": the budget and the
/// cost only when there is one.
fn period_text(name: &str, period: &PeriodUsage, budget: Option<u64>) -> String {
    let used = tokens_text(period.counted_tokens);
    let tokens = match budget {
        Some(budget) => format!("{name}: {used} of {} tokens", tokens_text(budget)),
        None => format!("{name}: {used} tokens"),
    };
    let mut parts = vec![tokens];
    parts.extend(
        period
            .cost_usd
            .map(|usd| format!("est. {}", cost_text(usd))),
    );
    parts.push(runs_text(period.runs));
    parts.join(", ")
}

/// "5-hour window: 82% used, resets at 12:40 PM, read 12m ago"; a rejected
/// one reads "limit reached" in place of its share. The share and the reset
/// only when known; when it was read, always.
fn window_text(window: &PlanWindow, now: DateTime<FixedOffset>) -> String {
    let mut parts = Vec::new();
    match (window.status, window.utilization) {
        (PlanStatus::Rejected, _) => parts.push("limit reached".to_owned()),
        (_, Some(share)) => parts.push(format!("{} used", percent_text(share * 100.0))),
        (_, None) => {}
    }
    parts.extend(
        window
            .resets_at
            .map(|at| format!("resets {}", at_text(at, now))),
    );
    parts.push(read_text(window.seen_at, now.with_timezone(&Utc)));
    format!("{}: {}", window_name(&window.window), parts.join(", "))
}

// ---- The status bar ----------------------------------------------------------

/// The status bar's left zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitsZoneVm {
    pub text: String,
    /// A hold, drawn in `status-warn`.
    pub held: bool,
}

/// The status bar's left zone: `None` unless connected with a status, or
/// when it has nothing to say.
///
/// While an intent is Queued and a hold on every intent other than `spacing`
/// exists, the first such hold ("Queue held: CPU use is at 91%"); else the
/// machine's numbers that are known ("CPU 91% · Memory 6.1 GB free · Disk
/// 80 GB free").
pub fn limits_zone(model: &ShellModel, now: DateTime<FixedOffset>) -> Option<LimitsZoneVm> {
    if model.connection() != Connection::Connected {
        return None;
    }
    let status = model.limits()?;
    let queued = model
        .intents()
        .iter()
        .any(|intent| intent.state == IntentState::Queued);
    if queued {
        if let Some(text) = status
            .holds
            .iter()
            .find_map(|hold| queue_held_text(hold, now))
        {
            return Some(LimitsZoneVm { text, held: true });
        }
    }
    let machine = &status.machine;
    let numbers: Vec<String> = [
        machine
            .cpu_percent
            .map(|percent| format!("CPU {}", percent_text(percent))),
        machine
            .memory
            .map(|memory| format!("Memory {} free", gb_text(memory.available_bytes))),
        least_free_disk(machine).map(|bytes| format!("Disk {} free", gb_text(bytes))),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!numbers.is_empty()).then(|| LimitsZoneVm {
        text: numbers.join(" · "),
        held: false,
    })
}

/// The left zone's text for `hold`; `None` for the holds it never shows:
/// `spacing`, and a repository's `disk`.
fn queue_held_text(hold: &Hold, now: DateTime<FixedOffset>) -> Option<String> {
    let what = match hold {
        Hold::Plan { until, .. } => format!(
            "the plan's limit is reached until {}",
            moment_text(*until, now)
        ),
        Hold::TokensWeek { .. } => "this week's token budget is used".to_owned(),
        Hold::TokensDay { .. } => "today's token budget is used".to_owned(),
        Hold::Disk {
            repo_id: None,
            available_bytes,
            ..
        } => format!("{} of disk space is free", gb_text(*available_bytes)),
        Hold::Memory {
            available_bytes, ..
        } => format!("{} of memory is free", gb_text(*available_bytes)),
        Hold::Cpu { percent, .. } => format!("CPU use is at {}", percent_text(*percent)),
        Hold::Disk {
            repo_id: Some(_), ..
        }
        | Hold::Spacing { .. } => return None,
    };
    Some(format!("Queue held: {what}"))
}

// ---- A queued intent ---------------------------------------------------------

/// The first hold of `status` that applies to an intent of `repo`: one on
/// every intent, or a `disk` hold of `repo`. `spacing` only when no other
/// applies: the daemon lists it before the repositories' disks, and a
/// minute's wait is the least of the reasons.
pub fn hold_for(status: &LimitsStatus, repo: RepoId) -> Option<&Hold> {
    let applies = |hold: &&Hold| match hold {
        Hold::Disk {
            repo_id: Some(id), ..
        } => *id == repo,
        _ => true,
    };
    let mut holds = status.holds.iter().filter(applies);
    holds
        .clone()
        .find(|hold| !matches!(hold, Hold::Spacing { .. }))
        .or_else(|| holds.next())
}

/// A queued intent's sentence for `hold`: "Waiting: CPU use is at 91%. The
/// limit is 85%."
pub fn hold_reason(hold: &Hold, now: DateTime<FixedOffset>) -> String {
    match hold {
        Hold::Plan {
            resets_at: Some(at),
            ..
        } => format!(
            "Waiting: the plan's usage limit is reached. It resets {}.",
            at_text(*at, now)
        ),
        Hold::Plan {
            resets_at: None,
            until,
            ..
        } => format!(
            "Waiting: the plan's usage limit is reached. The queue tries again {}.",
            at_text(*until, now)
        ),
        Hold::TokensWeek { budget, until, .. } => format!(
            "Waiting: this week's token budget ({}) is used. A new week starts {}.",
            tokens_text(*budget),
            at_text(*until, now)
        ),
        Hold::TokensDay { budget, until, .. } => format!(
            "Waiting: today's token budget ({}) is used. A new day starts {}.",
            tokens_text(*budget),
            at_text(*until, now)
        ),
        Hold::Disk {
            repo_id,
            available_bytes,
            min_free_gb,
        } => {
            let place = match repo_id {
                Some(_) => "where this repository is",
                None => "where SmithAgents keeps its data",
            };
            format!(
                "Waiting: {} of disk space is free {place}. The limit is {}.",
                gb_text(*available_bytes),
                LimitField::Disk.value_label(Some(u64::from(*min_free_gb)))
            )
        }
        Hold::Memory {
            available_bytes,
            min_free_gb,
        } => format!(
            "Waiting: {} of memory is free. The limit is {}.",
            gb_text(*available_bytes),
            LimitField::Memory.value_label(Some(u64::from(*min_free_gb)))
        ),
        Hold::Cpu {
            percent,
            max_percent,
        } => format!(
            "Waiting: CPU use is at {}. The limit is {}.",
            percent_text(*percent),
            LimitField::Cpu.value_label(Some(u64::from(*max_percent)))
        ),
        Hold::Spacing { .. } => {
            "Waiting: measuring the machine before the next agent starts.".to_owned()
        }
    }
}
