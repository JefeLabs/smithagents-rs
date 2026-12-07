//! The texts of the limits: every number and sentence Settings, a
//! runtime's popover and a queued intent show about them, derived without
//! GPUI so it can be unit-tested.
//!
//! A reading that is not known is said to be so, or left out of its line; it
//! never reads as zero, and a reading beside its limit never reads on the
//! other side of it. A time reads in the [`LocalZone`] it is given.

use chrono::{DateTime, FixedOffset, NaiveTime, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::ids::RepoId;
use smithagents_core::intent::IntentState;
use smithagents_core::limits::{
    Hold, Limits, LimitsStatus, MachineStatus, PeriodUsage, PlanStatus, PlanWindow, GIB,
};

use crate::intent_vm::age_text;
use crate::model::{Connection, ShellModel};
use crate::sign_ins_vm::{queue_held_sign_in_text, sign_in_hold};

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

/// Bytes in GB of 2^30, to the nearest: one decimal under 10 GB, a trailing
/// ".0" dropped, and whole GB from 10 up: "6.1 GB", "16 GB", "120 GB".
pub fn gb_text(bytes: u64) -> String {
    let (bytes, gib) = (u128::from(bytes), u128::from(GIB));
    let tenths = (bytes * 10 + gib / 2) / gib;
    if tenths < 100 {
        format!("{} GB", one_decimal(tenths))
    } else {
        format!("{} GB", (bytes + gib / 2) / gib)
    }
}

/// Free memory or disk space, as [`gb_text`] reads it but rounded down. The
/// queue holds while free space is below its limit, so space under a limit
/// never reads as the limit ("3.9 GB", not "4 GB", for 3.97 GB), and space at
/// or above it never reads as under it. A count half a byte short of a tenth
/// counts as that tenth: a tenth of 2^30 bytes is no whole number of bytes,
/// and the count nearest to it reads as it ("6.1 GB" for 6,549,825,126 bytes,
/// as the design shows it). A limit is a whole number of GB, a whole number
/// of bytes, so that half byte never lifts space under it to it.
pub fn free_gb_text(bytes: u64) -> String {
    let tenths = (u128::from(bytes) * 10 + 5) / u128::from(GIB);
    if tenths < 100 {
        format!("{} GB", one_decimal(tenths))
    } else {
        format!("{} GB", tenths / 10)
    }
}

/// A count of tokens, to the nearest, with one decimal of K, M or B, a
/// trailing ".0" dropped ("22.7K", "3.2M", "5B"); one that rounds to 1000 of
/// a unit takes the next ("1M", not "1000K"). Below 1000 as it is.
pub fn tokens_text(tokens: u64) -> String {
    shown_tokens(u128::from(tokens), nearest).1
}

/// Tokens used, as [`tokens_text`] reads them but rounded down, and never on
/// the other side of `budget`'s own text. The queue holds once the count
/// reaches its budget, so a count that has reached it reads at least the
/// budget's text, and one under it reads below that text ("4.9M of 5M", not
/// "5M of 5M", for 4,960,000).
///
/// Rounding down alone does that for every budget Settings offers, each a
/// whole tenth of its unit. A budget set otherwise through the API reads to
/// the nearest tenth, so a count beside it is moved to its side: "7.6M of
/// 7.6M" for 7,570,000 of 7,560,000, and "7.4M of 7.5M" for 7,530,000 of
/// 7,540,000. With no budget, rounded down.
pub fn used_tokens_text(tokens: u64, budget: Option<u64>) -> String {
    let (shown, text) = shown_tokens(u128::from(tokens), round_down);
    let Some(budget) = budget else {
        return text;
    };
    let (limit, limit_text) = shown_tokens(u128::from(budget), nearest);
    if tokens >= budget && shown < limit {
        limit_text
    } else if tokens < budget && shown >= limit {
        // The largest count a text shows below the budget's.
        shown_tokens(limit.saturating_sub(1), round_down).1
    } else {
        text
    }
}

/// `n` in units, to the nearest.
fn nearest(n: u128, unit: u128) -> u128 {
    (n + unit / 2) / unit
}

/// `n` in whole units, rounded down.
fn round_down(n: u128, unit: u128) -> u128 {
    n / unit
}

/// The text of `tokens`, with the count it stands for: below 1000 as they
/// are, else in the first of K, M and B in which `divide` gives fewer than
/// 10,000 tenths (B when none does), with one decimal.
fn shown_tokens(tokens: u128, divide: fn(u128, u128) -> u128) -> (u128, String) {
    const UNITS: [(u128, &str); 3] = [(1_000, "K"), (1_000_000, "M"), (1_000_000_000, "B")];
    if tokens < 1_000 {
        return (tokens, tokens.to_string());
    }
    let tenths_of = |unit: u128| divide(tokens * 10, unit);
    let (unit, suffix) = UNITS
        .into_iter()
        .find(|&(unit, _)| tenths_of(unit) < 10_000)
        .unwrap_or(UNITS[UNITS.len() - 1]);
    let tenths = tenths_of(unit);
    (
        tenths * unit / 10,
        format!("{}{suffix}", one_decimal(tenths)),
    )
}

/// A cost in dollars, with two decimals: "$41.20".
pub fn cost_text(usd: f64) -> String {
    format!("${usd:.2}")
}

/// A share in percent, rounded to a whole one: "91%".
pub fn percent_text(percent: f64) -> String {
    format!("{}%", percent.round())
}

/// CPU use, to the nearest whole percent but on the side of `max_percent`
/// it is on: above the limit it reads at least one more than the limit
/// ("86%" for 85.3 over 85), at or below it no more than the limit. With no
/// limit, the nearest percent.
///
/// The queue holds while CPU use is above its limit, so a use that holds it
/// never reads as the limit itself, nor one that does not as over it. Away
/// from the limit the figure stays the nearest ("91%" for 91.3 over 85, as
/// the design shows it), where rounding up would say more than was read.
/// The hold sentence, a runtime's popover and the `Now` block all read CPU
/// use through this, so they never disagree.
pub fn cpu_text(percent: f64, max_percent: Option<u8>) -> String {
    let shown = percent.round();
    let shown = match max_percent.map(f64::from) {
        Some(max) if percent > max => shown.max(max + 1.0),
        Some(max) => shown.min(max),
        None => shown,
    };
    format!("{shown}%")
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

/// The local time of an instant, in the zone the app shows times in: with
/// the offset the zone has at that instant, so a time on the other side of
/// a clock change reads its own hour. The app gives [`chrono::Local`]; a
/// test gives a zone of its own, never the machine's.
pub trait LocalZone {
    fn local(&self, at: DateTime<Utc>) -> DateTime<FixedOffset>;
}

/// The machine's zone, with its clock changes.
impl LocalZone for chrono::Local {
    fn local(&self, at: DateTime<Utc>) -> DateTime<FixedOffset> {
        at.with_timezone(self).fixed_offset()
    }
}

/// A zone with one offset all year.
impl LocalZone for FixedOffset {
    fn local(&self, at: DateTime<Utc>) -> DateTime<FixedOffset> {
        at.with_timezone(self)
    }
}

/// `at` in `zone`: "12:40 PM" when it is still to come today
/// ([`is_later_today`]); "Nov 30 at 12:00 AM" on any other day, and for a
/// moment that has passed, also earlier today ("Nov 28 at 9:00 AM").
pub fn moment_text(at: DateTime<Utc>, now: DateTime<Utc>, zone: &dyn LocalZone) -> String {
    let local = zone.local(at);
    let time = local.format("%-I:%M %p");
    if is_later_today(at, now, zone) {
        time.to_string()
    } else {
        format!("{} at {time}", local.format("%b %-d"))
    }
}

/// "at 12:40 PM", or "on Nov 30 at 12:00 AM", as [`moment_text`] reads `at`.
pub fn at_text(at: DateTime<Utc>, now: DateTime<Utc>, zone: &dyn LocalZone) -> String {
    let preposition = if is_later_today(at, now, zone) {
        "at"
    } else {
        "on"
    };
    format!("{preposition} {}", moment_text(at, now, zone))
}

/// Whether `at` is still to come today: not before `now`, and on the day
/// `now` is on in `zone` or exactly the midnight that ends it.
///
/// A moment that has passed reads with its date. A queued intent's reason
/// reads the last status the app has, also while it is not connected, so a
/// hold's time can be past: a day budget read on Sunday morning that ended
/// at the midnight that began Sunday must not read "at 12:00 AM", which says
/// tonight.
fn is_later_today(at: DateTime<Utc>, now: DateTime<Utc>, zone: &dyn LocalZone) -> bool {
    if at < now {
        return false;
    }
    let at = zone.local(at).naive_local();
    let today = zone.local(now).date_naive();
    at.date() == today
        || today
            .succ_opt()
            .is_some_and(|tomorrow| at == tomorrow.and_time(NaiveTime::MIN))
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
/// free of those with a reading. `limits` gives the CPU limit and the
/// budgets the readings are shown against.
pub fn now_lines(
    status: &LimitsStatus,
    limits: &Limits,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Vec<NowLine> {
    let machine = &status.machine;
    let cpu = match machine.cpu_percent {
        Some(percent) => format!(
            "CPU {} over the last minute",
            cpu_text(percent, limits.cpu_max_percent)
        ),
        None => not_read_text("CPU use"),
    };
    let memory = match machine.memory {
        Some(memory) => format!(
            "Memory {} free of {}",
            free_gb_text(memory.available_bytes),
            gb_text(memory.total_bytes)
        ),
        None => not_read_text("Memory"),
    };
    let disk = match least_free_disk(machine) {
        Some(bytes) => format!("Disk {} free", free_gb_text(bytes)),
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
            window_text(window, now, zone),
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
    let used = used_tokens_text(period.counted_tokens, budget);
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
fn window_text(window: &PlanWindow, now: DateTime<Utc>, zone: &dyn LocalZone) -> String {
    let mut parts = Vec::new();
    match (window.status, window.utilization) {
        (PlanStatus::Rejected, _) => parts.push("limit reached".to_owned()),
        (_, Some(share)) => parts.push(format!("{} used", percent_text(share * 100.0))),
        (_, None) => {}
    }
    parts.extend(
        window
            .resets_at
            .map(|at| format!("resets {}", at_text(at, now, zone))),
    );
    parts.push(read_text(window.seen_at, now));
    format!("{}: {}", window_name(&window.window), parts.join(", "))
}

// ---- A runtime's popover ------------------------------------------------------

/// What a runtime's popover says, while connected with a status
/// ([`runtime_info`]). The Workspace card shows it on the runtime's line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeInfoVm {
    /// While an intent is Queued and a hold on every intent other than
    /// `spacing` exists: the first such hold ("Queue held: CPU use is at
    /// 91%"), drawn in `status-warn`.
    pub held: Option<String>,
    /// The machine's numbers that are known, in this order: "CPU 91%",
    /// "Memory 6.1 GB free", "Disk 80 GB free". A number that is not
    /// available is left out.
    pub readings: Vec<String>,
}

impl RuntimeInfoVm {
    /// One line for a screen reader: the hold, then the readings, joined
    /// with ", ".
    pub fn text(&self) -> String {
        self.held
            .iter()
            .chain(&self.readings)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// What the popover says while connected before the daemon's status is
/// known, or when it holds nothing to say.
pub const NO_READINGS_TEXT: &str = "No readings yet.";

/// What a runtime's popover says: `None` unless connected with the limits'
/// status or the sign-in overview known.
///
/// The hold is, while an intent is Queued, first a program's sign-in hold
/// (the first program of [`AgentProgram::ALL`] that is held for its sign-in
/// and has a Queued intent), then the first limits hold on every intent
/// other than `spacing`; the readings are the machine's numbers that are
/// known (none without the limits' status), read against the model's limits
/// as the `Now` block reads them.
pub fn runtime_info(
    model: &ShellModel,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Option<RuntimeInfoVm> {
    if model.connection() != Connection::Connected {
        return None;
    }
    if model.limits().is_none() && model.sign_ins().is_none() {
        return None;
    }
    let queued = model
        .intents()
        .iter()
        .any(|intent| intent.state == IntentState::Queued);
    let held = queued
        .then(|| {
            sign_in_queue_hold(model).or_else(|| {
                model.limits()?.holds.iter().find_map(|hold| {
                    hold.on_every_intent()
                        .then(|| queue_held_text(hold, now, zone))
                        .flatten()
                })
            })
        })
        .flatten();
    let Some(status) = model.limits() else {
        return Some(RuntimeInfoVm {
            held,
            readings: Vec::new(),
        });
    };
    let machine = &status.machine;
    let max_percent = model
        .agent_defaults()
        .and_then(|defaults| defaults.limits.cpu_max_percent);
    let readings = [
        machine
            .cpu_percent
            .map(|percent| format!("CPU {}", cpu_text(percent, max_percent))),
        machine
            .memory
            .map(|memory| format!("Memory {} free", free_gb_text(memory.available_bytes))),
        least_free_disk(machine).map(|bytes| format!("Disk {} free", free_gb_text(bytes))),
    ]
    .into_iter()
    .flatten()
    .collect();
    Some(RuntimeInfoVm { held, readings })
}

/// The popover's sentence for the first program, in [`AgentProgram::ALL`]
/// order, that is held for its sign-in while an intent of it is Queued (an
/// intent with no program uses the defaults' program).
fn sign_in_queue_hold(model: &ShellModel) -> Option<String> {
    let overview = model.sign_ins()?;
    let default = model
        .agent_defaults()
        .map(|defaults| defaults.program)
        .unwrap_or_default();
    let intents = model.intents();
    AgentProgram::ALL.into_iter().find_map(|program| {
        let reason = sign_in_hold(overview, program)?;
        intents
            .iter()
            .any(|intent| {
                intent.state == IntentState::Queued && intent.program.unwrap_or(default) == program
            })
            .then(|| queue_held_sign_in_text(program, reason))
            .flatten()
    })
}

/// The popover's sentence for a hold on every intent; `None` for
/// `spacing`, which it never shows.
fn queue_held_text(hold: &Hold, now: DateTime<Utc>, zone: &dyn LocalZone) -> Option<String> {
    let what = match hold {
        Hold::Plan { until, .. } => format!(
            "the plan's limit is reached until {}",
            moment_text(*until, now, zone)
        ),
        Hold::TokensWeek { .. } => "this week's token budget is used".to_owned(),
        Hold::TokensDay { .. } => "today's token budget is used".to_owned(),
        Hold::Disk {
            available_bytes, ..
        } => format!("{} of disk space is free", free_gb_text(*available_bytes)),
        Hold::Memory {
            available_bytes, ..
        } => format!("{} of memory is free", free_gb_text(*available_bytes)),
        Hold::Cpu {
            percent,
            max_percent,
        } => format!("CPU use is at {}", cpu_text(*percent, Some(*max_percent))),
        Hold::Spacing { .. } => return None,
    };
    Some(format!("Queue held: {what}"))
}

// ---- A queued intent ---------------------------------------------------------

/// The first hold of `status` that applies to an intent of `repo`, with
/// `spacing` after every other: one on every intent, or a `disk` hold of
/// `repo`. The daemon lists `spacing` before the repositories' disks, and a
/// minute's wait is the least of the reasons.
pub fn hold_for(status: &LimitsStatus, repo: RepoId) -> Option<&Hold> {
    let applies = |hold: &&Hold| {
        hold.on_every_intent()
            || matches!(hold, Hold::Disk { repo_id: Some(id), .. } if *id == repo)
    };
    let mut holds = status.holds.iter().filter(applies);
    holds
        .clone()
        .find(|hold| !matches!(hold, Hold::Spacing { .. }))
        .or_else(|| holds.next())
}

/// A queued intent's sentence for `hold`: "Waiting: CPU use is at 91%. The
/// limit is 85%."
pub fn hold_reason(hold: &Hold, now: DateTime<Utc>, zone: &dyn LocalZone) -> String {
    match hold {
        Hold::Plan {
            resets_at: Some(at),
            ..
        } => format!(
            "Waiting: the plan's usage limit is reached. It resets {}.",
            at_text(*at, now, zone)
        ),
        Hold::Plan {
            resets_at: None,
            until,
            ..
        } => format!(
            "Waiting: the plan's usage limit is reached. The queue tries again {}.",
            at_text(*until, now, zone)
        ),
        Hold::TokensWeek { budget, until, .. } => format!(
            "Waiting: this week's token budget ({}) is used. A new week starts {}.",
            tokens_text(*budget),
            at_text(*until, now, zone)
        ),
        Hold::TokensDay { budget, until, .. } => format!(
            "Waiting: today's token budget ({}) is used. A new day starts {}.",
            tokens_text(*budget),
            at_text(*until, now, zone)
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
                free_gb_text(*available_bytes),
                LimitField::Disk.value_label(Some(u64::from(*min_free_gb)))
            )
        }
        Hold::Memory {
            available_bytes,
            min_free_gb,
        } => format!(
            "Waiting: {} of memory is free. The limit is {}.",
            free_gb_text(*available_bytes),
            LimitField::Memory.value_label(Some(u64::from(*min_free_gb)))
        ),
        Hold::Cpu {
            percent,
            max_percent,
        } => format!(
            "Waiting: CPU use is at {}. The limit is {}.",
            cpu_text(*percent, Some(*max_percent)),
            LimitField::Cpu.value_label(Some(u64::from(*max_percent)))
        ),
        Hold::Spacing { .. } => {
            "Waiting: measuring the machine before the next agent starts.".to_owned()
        }
    }
}
