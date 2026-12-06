//! Resource and usage limits: the limits the owner sets in the agent
//! defaults, the usage a run reports, the plan's windows, and the status the
//! daemon serves at `GET /v1/limits` and sends as `limits_updated`.
//!
//! A **limit** is a number the owner sets; a **hold** is a limit crossed now,
//! so queued intents wait. Every limit is off unless set.

use std::fmt::Display;
use std::ops::RangeInclusive;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::agent::AgentProgram;
use crate::ids::RepoId;

/// One gigabyte, as the limits count it: 2^30 bytes, for memory and disk.
pub const GIB: u64 = 1 << 30;

/// The limits the owner sets, part of the agent defaults. `None` (or `0` on
/// the wire) and `false` are off; a record without a field reads it as off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct Limits {
    /// Holds while the mean CPU use of the last minute is above it.
    pub cpu_max_percent: Option<u8>,
    /// Holds while the free memory, in GB, is below it.
    pub memory_min_free_gb: Option<u32>,
    /// Holds while the free disk space, in GB, is below it.
    pub disk_min_free_gb: Option<u32>,
    /// Holds while the day's counted tokens have reached it.
    pub tokens_per_day: Option<u64>,
    /// Holds while the week's counted tokens have reached it.
    pub tokens_per_week: Option<u64>,
    /// Holds while the plan refuses requests.
    pub hold_on_plan_limit: bool,
}

impl Limits {
    /// The values accepted for `cpu_max_percent`.
    pub const CPU_MAX_PERCENT: RangeInclusive<u8> = 10..=99;
    /// The values accepted for `memory_min_free_gb`.
    pub const MEMORY_MIN_FREE_GB: RangeInclusive<u32> = 1..=1024;
    /// The values accepted for `disk_min_free_gb`.
    pub const DISK_MIN_FREE_GB: RangeInclusive<u32> = 1..=100_000;
    /// The values accepted for `tokens_per_day` and `tokens_per_week`.
    pub const TOKENS: RangeInclusive<u64> = 1_000..=1_000_000_000_000;

    /// Every `Some(0)` read as `None` (off).
    pub fn without_zeros(self) -> Limits {
        Limits {
            cpu_max_percent: self.cpu_max_percent.filter(|&n| n != 0),
            memory_min_free_gb: self.memory_min_free_gb.filter(|&n| n != 0),
            disk_min_free_gb: self.disk_min_free_gb.filter(|&n| n != 0),
            tokens_per_day: self.tokens_per_day.filter(|&n| n != 0),
            tokens_per_week: self.tokens_per_week.filter(|&n| n != 0),
            hold_on_plan_limit: self.hold_on_plan_limit,
        }
    }

    /// [`Self::without_zeros`], then every value checked against its range,
    /// in the struct's order. The error names the first field out of range
    /// and its range.
    pub fn validated(self) -> Result<Limits, String> {
        let limits = self.without_zeros();
        in_range(
            "cpu_max_percent",
            limits.cpu_max_percent,
            Self::CPU_MAX_PERCENT,
        )?;
        in_range(
            "memory_min_free_gb",
            limits.memory_min_free_gb,
            Self::MEMORY_MIN_FREE_GB,
        )?;
        in_range(
            "disk_min_free_gb",
            limits.disk_min_free_gb,
            Self::DISK_MIN_FREE_GB,
        )?;
        in_range("tokens_per_day", limits.tokens_per_day, Self::TOKENS)?;
        in_range("tokens_per_week", limits.tokens_per_week, Self::TOKENS)?;
        Ok(limits)
    }

    /// Every limit is off: nothing holds the queue, and a start asks the
    /// limits nothing. The one place that says so; it names every member,
    /// so a limit added later cannot be left out.
    pub fn is_off(&self) -> bool {
        let Limits {
            cpu_max_percent,
            memory_min_free_gb,
            disk_min_free_gb,
            tokens_per_day,
            tokens_per_week,
            hold_on_plan_limit,
        } = self;
        cpu_max_percent.is_none()
            && memory_min_free_gb.is_none()
            && disk_min_free_gb.is_none()
            && tokens_per_day.is_none()
            && tokens_per_week.is_none()
            && !hold_on_plan_limit
    }

    /// A CPU, memory or disk limit, or the plan hold, is on: starts are
    /// spaced. A token budget alone spaces nothing.
    pub fn spaces_starts(&self) -> bool {
        self.cpu_max_percent.is_some()
            || self.memory_min_free_gb.is_some()
            || self.disk_min_free_gb.is_some()
            || self.hold_on_plan_limit
    }
}

/// `Err` with the message the API answers when `value` is set and outside
/// `range`.
fn in_range<T: PartialOrd + Display>(
    field: &str,
    value: Option<T>,
    range: RangeInclusive<T>,
) -> Result<(), String> {
    match value {
        Some(value) if !range.contains(&value) => Err(format!(
            "{field} must be {} to {} (0 or null turns it off)",
            range.start(),
            range.end()
        )),
        _ => Ok(()),
    }
}

/// The tokens and cost one run reported.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TurnUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub cost_usd: Option<f64>,
}

impl TurnUsage {
    /// What a budget counts: input, output and cache-write tokens. Cache
    /// reads are recorded and shown, never counted.
    pub fn counted_tokens(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.output_tokens)
            .saturating_add(self.cache_creation_tokens)
    }
}

/// The plan's answer to the latest request in a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Allowed,
    AllowedWarning,
    Rejected,
}

/// What one line of the agent CLI said about a plan window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RateLimitReading {
    pub status: PlanStatus,
    /// The window's name as the CLI wrote it, or `unknown`.
    pub window: String,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub resets_at: Option<DateTime<Utc>>,
    /// The share of the window used, 0 to 1, when known.
    pub utilization: Option<f64>,
}

/// The newest reading of one plan window, with when it was read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PlanWindow {
    /// The program whose plan it is; a reading without one is Claude Code's.
    #[serde(default)]
    pub program: AgentProgram,
    pub window: String,
    pub status: PlanStatus,
    pub utilization: Option<f64>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub resets_at: Option<DateTime<Utc>>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub seen_at: DateTime<Utc>,
}

/// Memory a program can still get, and the machine's memory, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MemoryReading {
    pub available_bytes: u64,
    pub total_bytes: u64,
}

/// Space the daemon's user can still write on a disk, and its size, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DiskReading {
    pub available_bytes: u64,
    pub total_bytes: u64,
}

/// One disk the daemon watches: the home (`repo_id: None`) or a
/// repository's folder. The numbers are `None` while they cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DiskStatus {
    pub repo_id: Option<RepoId>,
    pub available_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

/// The machine as last read. A reading that cannot be taken is `None`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MachineStatus {
    /// The mean CPU use of the last minute, 0 to 100.
    pub cpu_percent: Option<f64>,
    pub memory: Option<MemoryReading>,
    /// The home first, then the repositories.
    pub disks: Vec<DiskStatus>,
}

/// The runs of one period, from `from` to `to`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PeriodUsage {
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub from: DateTime<Utc>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub to: DateTime<Utc>,
    pub counted_tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    /// `None` when no run of the period reported a cost.
    pub cost_usd: Option<f64>,
    pub runs: u64,
}

/// The usage of the current day and week.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UsageStatus {
    pub day: PeriodUsage,
    pub week: PeriodUsage,
}

/// A limit crossed now. On the wire: `{"kind": "<snake_case hold>", ...}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Hold {
    /// The plan refuses requests. `resets_at` is `None` when the reading's
    /// reset time was not believed; `until` is when the queue tries again.
    /// A hold without `program` is Claude Code's.
    Plan {
        #[serde(default)]
        program: AgentProgram,
        window: String,
        #[cfg_attr(
            feature = "schema",
            schemars(schema_with = "crate::schema_helpers::opt_date_time")
        )]
        resets_at: Option<DateTime<Utc>>,
        #[cfg_attr(
            feature = "schema",
            schemars(schema_with = "crate::schema_helpers::date_time")
        )]
        until: DateTime<Utc>,
    },
    TokensWeek {
        used: u64,
        budget: u64,
        #[cfg_attr(
            feature = "schema",
            schemars(schema_with = "crate::schema_helpers::date_time")
        )]
        until: DateTime<Utc>,
    },
    TokensDay {
        used: u64,
        budget: u64,
        #[cfg_attr(
            feature = "schema",
            schemars(schema_with = "crate::schema_helpers::date_time")
        )]
        until: DateTime<Utc>,
    },
    /// Free space under the floor: at the home (`repo_id: None`) it holds
    /// every intent, at a repository's folder that repository's intents.
    Disk {
        repo_id: Option<RepoId>,
        available_bytes: u64,
        min_free_gb: u32,
    },
    Memory {
        available_bytes: u64,
        min_free_gb: u32,
    },
    Cpu {
        percent: f64,
        max_percent: u8,
    },
    /// An intent's agent started less than a minute ago.
    Spacing {
        #[cfg_attr(
            feature = "schema",
            schemars(schema_with = "crate::schema_helpers::date_time")
        )]
        until: DateTime<Utc>,
    },
}

impl Hold {
    /// Every hold but a repository's `disk`.
    pub fn on_every_intent(&self) -> bool {
        !matches!(
            self,
            Hold::Disk {
                repo_id: Some(_),
                ..
            }
        )
    }
}

/// What the daemon knows of the machine, the usage and the plan now, and
/// what holds the queue: the holds on every intent first, then the `disk`
/// holds of repositories.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LimitsStatus {
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub at: DateTime<Utc>,
    pub machine: MachineStatus,
    pub usage: UsageStatus,
    pub plan: Vec<PlanWindow>,
    pub holds: Vec<Hold>,
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::ids::RepoId;

    /// The design's `GET /v1/limits` example.
    const STATUS_EXAMPLE: &str = r#"{
      "at": "2026-11-28T15:04:05Z",
      "machine": {
        "cpu_percent": 91.3,
        "memory": {"available_bytes": 6549825126, "total_bytes": 17179869184},
        "disks": [
          {"repo_id": null, "available_bytes": 128849018880,
           "total_bytes": 494384795648},
          {"repo_id": "2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35",
           "available_bytes": 85899345920, "total_bytes": 1000204886016}
        ]
      },
      "usage": {
        "day": {"from": "2026-11-28T05:00:00Z", "to": "2026-11-29T05:00:00Z",
                "counted_tokens": 3200000, "input_tokens": 41000,
                "output_tokens": 310000, "cache_creation_tokens": 2849000,
                "cache_read_tokens": 61200000, "cost_usd": 41.2, "runs": 57},
        "week": {"from": "2026-11-23T05:00:00Z", "to": "2026-11-30T05:00:00Z",
                 "counted_tokens": 18900000, "input_tokens": 230000,
                 "output_tokens": 1870000, "cache_creation_tokens": 16800000,
                 "cache_read_tokens": 402000000, "cost_usd": 212.0, "runs": 301}
      },
      "plan": [
        {"program": "claude_code", "window": "five_hour", "status": "allowed_warning",
         "utilization": 0.82, "resets_at": "2026-11-28T17:40:00Z",
         "seen_at": "2026-11-28T14:52:00Z"}
      ],
      "holds": [
        {"kind": "cpu", "percent": 91.3, "max_percent": 85}
      ]
    }"#;

    /// The design's other hold objects.
    const HOLD_EXAMPLES: [&str; 6] = [
        r#"{"kind": "plan", "program": "claude_code", "window": "five_hour",
            "resets_at": "2026-11-28T17:40:00Z", "until": "2026-11-28T17:40:00Z"}"#,
        r#"{"kind": "tokens_week", "used": 50200000, "budget": 50000000,
            "until": "2026-11-30T05:00:00Z"}"#,
        r#"{"kind": "tokens_day", "used": 5100000, "budget": 5000000,
            "until": "2026-11-29T05:00:00Z"}"#,
        r#"{"kind": "disk", "repo_id": null, "available_bytes": 8804682957,
            "min_free_gb": 10}"#,
        r#"{"kind": "memory", "available_bytes": 3328599654, "min_free_gb": 4}"#,
        r#"{"kind": "spacing", "until": "2026-11-28T15:05:00Z"}"#,
    ];

    #[test]
    fn the_designs_status_example_reads_and_writes_back_the_same() {
        let example: Value = serde_json::from_str(STATUS_EXAMPLE).unwrap();
        let status: LimitsStatus = serde_json::from_value(example.clone()).unwrap();
        assert_eq!(serde_json::to_value(&status).unwrap(), example);
        assert_eq!(
            status.holds,
            [Hold::Cpu {
                percent: 91.3,
                max_percent: 85
            }]
        );
        assert_eq!(status.machine.disks[0].repo_id, None);
    }

    #[test]
    fn every_hold_has_the_designs_shape() {
        for json in HOLD_EXAMPLES {
            let value: Value = serde_json::from_str(json).unwrap();
            let hold: Hold = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(&hold).unwrap(), value, "{json}");
        }
        let home = Hold::Disk {
            repo_id: None,
            available_bytes: 1,
            min_free_gb: 1,
        };
        let repo = Hold::Disk {
            repo_id: Some(RepoId::new()),
            available_bytes: 1,
            min_free_gb: 1,
        };
        assert!(home.on_every_intent() && !repo.on_every_intent());
    }

    #[test]
    fn a_reading_without_a_program_is_claude_codes() {
        let window: PlanWindow = serde_json::from_str(
            r#"{"window": "five_hour", "status": "rejected", "utilization": null,
                "resets_at": null, "seen_at": "2026-11-28T14:52:00Z"}"#,
        )
        .unwrap();
        assert_eq!(window.program, AgentProgram::ClaudeCode);
        let hold: Hold = serde_json::from_str(
            r#"{"kind": "plan", "window": "five_hour", "resets_at": null,
                "until": "2026-11-28T17:40:00Z"}"#,
        )
        .unwrap();
        assert!(matches!(
            hold,
            Hold::Plan {
                program: AgentProgram::ClaudeCode,
                ..
            }
        ));

        let agy_window: Value = serde_json::from_str(
            r#"{"program": "agy", "window": "gemini_models.five_hour", "status": "allowed",
                "utilization": 0.01, "resets_at": "2026-11-28T18:10:00Z",
                "seen_at": "2026-11-28T14:50:00Z"}"#,
        )
        .unwrap();
        let window: PlanWindow = serde_json::from_value(agy_window.clone()).unwrap();
        assert_eq!(window.program, AgentProgram::Agy);
        assert_eq!(serde_json::to_value(&window).unwrap(), agy_window);
        let agy_hold: Value = serde_json::from_str(
            r#"{"kind": "plan", "program": "agy", "window": "gemini_models.five_hour",
                "resets_at": null, "until": "2026-11-28T17:40:00Z"}"#,
        )
        .unwrap();
        let hold: Hold = serde_json::from_value(agy_hold.clone()).unwrap();
        assert!(matches!(
            hold,
            Hold::Plan {
                program: AgentProgram::Agy,
                ..
            }
        ));
        assert_eq!(serde_json::to_value(&hold).unwrap(), agy_hold);
    }

    #[test]
    fn a_plan_hold_stays_on_every_intent_for_the_app() {
        // Decision 13: the server routes a plan hold by its program; the
        // app reads this for its "Queue held:" and "Waiting:" lines.
        let hold = Hold::Plan {
            program: AgentProgram::Codex,
            window: "five_hour".into(),
            resets_at: None,
            until: DateTime::UNIX_EPOCH,
        };
        assert!(hold.on_every_intent());
    }

    #[test]
    fn limits_are_off_unless_set_and_zero_is_off() {
        assert_eq!(
            serde_json::from_str::<Limits>("{}").unwrap(),
            Limits::default()
        );
        let zeros = Limits {
            cpu_max_percent: Some(0),
            memory_min_free_gb: Some(0),
            disk_min_free_gb: Some(0),
            tokens_per_day: Some(0),
            tokens_per_week: Some(0),
            hold_on_plan_limit: false,
        };
        assert_eq!(zeros.validated(), Ok(Limits::default()));
        assert!(!Limits::default().spaces_starts());
        assert!(!Limits {
            tokens_per_day: Some(5_000),
            tokens_per_week: Some(5_000),
            ..Default::default()
        }
        .spaces_starts());
        assert!(Limits {
            hold_on_plan_limit: true,
            ..Default::default()
        }
        .spaces_starts());
        for machine in [
            Limits {
                cpu_max_percent: Some(80),
                ..Default::default()
            },
            Limits {
                memory_min_free_gb: Some(4),
                ..Default::default()
            },
            Limits {
                disk_min_free_gb: Some(10),
                ..Default::default()
            },
        ] {
            assert!(machine.spaces_starts(), "{machine:?}");
        }
    }

    #[test]
    fn every_limit_off_is_off_and_any_one_on_is_not() {
        assert!(Limits::default().is_off());
        // Every member is named here: a limit added later fails to compile
        // until it has its case below.
        let Limits {
            cpu_max_percent: _,
            memory_min_free_gb: _,
            disk_min_free_gb: _,
            tokens_per_day: _,
            tokens_per_week: _,
            hold_on_plan_limit: _,
        } = Limits::default();
        let one = |f: fn(&mut Limits)| {
            let mut l = Limits::default();
            f(&mut l);
            l
        };
        for on in [
            one(|l| l.cpu_max_percent = Some(85)),
            one(|l| l.memory_min_free_gb = Some(4)),
            one(|l| l.disk_min_free_gb = Some(10)),
            one(|l| l.tokens_per_day = Some(5_000)),
            one(|l| l.tokens_per_week = Some(5_000)),
            one(|l| l.hold_on_plan_limit = true),
        ] {
            assert!(!on.is_off(), "{on:?}");
        }
    }

    #[test]
    fn a_limit_outside_its_range_is_refused_with_its_name_and_range() {
        let one = |f: fn(&mut Limits)| {
            let mut l = Limits::default();
            f(&mut l);
            l
        };
        for (limits, field, range) in [
            (
                one(|l| l.cpu_max_percent = Some(9)),
                "cpu_max_percent",
                "10 to 99",
            ),
            (
                one(|l| l.cpu_max_percent = Some(100)),
                "cpu_max_percent",
                "10 to 99",
            ),
            (
                one(|l| l.memory_min_free_gb = Some(1025)),
                "memory_min_free_gb",
                "1 to 1024",
            ),
            (
                one(|l| l.disk_min_free_gb = Some(100_001)),
                "disk_min_free_gb",
                "1 to 100000",
            ),
            (
                one(|l| l.tokens_per_day = Some(999)),
                "tokens_per_day",
                "1000 to 1000000000000",
            ),
            (
                one(|l| l.tokens_per_week = Some(1_000_000_000_001)),
                "tokens_per_week",
                "1000 to 1000000000000",
            ),
        ] {
            assert_eq!(
                limits.validated(),
                Err(format!("{field} must be {range} (0 or null turns it off)"))
            );
        }

        // Both ends of every range are accepted, and kept as they are.
        for (low, high) in [
            (
                one(|l| l.cpu_max_percent = Some(10)),
                one(|l| l.cpu_max_percent = Some(99)),
            ),
            (
                one(|l| l.memory_min_free_gb = Some(1)),
                one(|l| l.memory_min_free_gb = Some(1024)),
            ),
            (
                one(|l| l.disk_min_free_gb = Some(1)),
                one(|l| l.disk_min_free_gb = Some(100_000)),
            ),
            (
                one(|l| l.tokens_per_day = Some(1_000)),
                one(|l| l.tokens_per_day = Some(1_000_000_000_000)),
            ),
            (
                one(|l| l.tokens_per_week = Some(1_000)),
                one(|l| l.tokens_per_week = Some(1_000_000_000_000)),
            ),
        ] {
            assert_eq!(low.clone().validated(), Ok(low));
            assert_eq!(high.clone().validated(), Ok(high));
        }

        // The first refusal, in the struct's order, is the one reported.
        let two = Limits {
            memory_min_free_gb: Some(2_000),
            tokens_per_day: Some(1),
            ..Default::default()
        };
        assert_eq!(
            two.validated(),
            Err("memory_min_free_gb must be 1 to 1024 (0 or null turns it off)".to_owned())
        );
    }

    #[test]
    fn counted_tokens_leave_out_cache_reads() {
        let u = TurnUsage {
            input_tokens: 2,
            output_tokens: 13,
            cache_creation_tokens: 22_678,
            cache_read_tokens: 12_067,
            cost_usd: Some(0.0920527),
        };
        assert_eq!(u.counted_tokens(), 22_693);
        let full = TurnUsage {
            input_tokens: u64::MAX,
            output_tokens: 1,
            ..Default::default()
        };
        assert_eq!(full.counted_tokens(), u64::MAX);
    }

    #[test]
    fn a_gigabyte_is_two_to_the_thirtieth_bytes() {
        assert_eq!(GIB, 1_073_741_824);
    }
}
