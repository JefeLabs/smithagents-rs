//! The texts of the limits: every number and sentence Settings, a
//! runtime's popover and a queued intent show about them, as pure functions
//! of the status, the limits and a fixed time.

mod common;

use chrono::{DateTime, Duration, FixedOffset, Utc};
use common::intents::{intent, model_with};
use smithagents_app::limits_vm::*;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_core::agent::AgentProgram;
use smithagents_core::ids::RepoId;
use smithagents_core::intent::{AgentDefaults, IntentState, Phase};
use smithagents_core::limits::{
    Hold, Limits, LimitsStatus, MemoryReading, PlanStatus, PlanWindow, GIB,
};
use smithagents_core::sign_ins::{SignInChoice, SignInHoldReason, SignInsOverview};

/// The design's moment: Saturday 2026-11-28, on a machine five hours behind
/// UTC.
const NOW: &str = "2026-11-28T10:04:05-05:00";

/// The repository of the design's second disk.
const REPO: &str = "2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35";

/// The design's `GET /v1/limits` example.
const EXAMPLE: &str = r#"{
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
    {"window": "five_hour", "status": "allowed_warning", "utilization": 0.82,
     "resets_at": "2026-11-28T17:40:00Z", "seen_at": "2026-11-28T14:52:00Z"}
  ],
  "holds": [
    {"kind": "cpu", "percent": 91.3, "max_percent": 85}
  ]
}"#;

/// The instant of an RFC 3339 time, and its offset as a zone of one offset.
fn local(text: &str) -> (DateTime<Utc>, FixedOffset) {
    let time = DateTime::parse_from_rfc3339(text).unwrap();
    (time.with_timezone(&Utc), *time.offset())
}

fn now() -> DateTime<Utc> {
    local(NOW).0
}

fn zone() -> FixedOffset {
    local(NOW).1
}

/// A zone that moves from one offset to another at `change`, as a zone
/// does at a clock change.
struct Changing {
    before: FixedOffset,
    after: FixedOffset,
    change: DateTime<Utc>,
}

impl LocalZone for Changing {
    fn local(&self, at: DateTime<Utc>) -> DateTime<FixedOffset> {
        let offset = if at < self.change {
            self.before
        } else {
            self.after
        };
        at.with_timezone(&offset)
    }
}

fn hours(n: i32) -> FixedOffset {
    FixedOffset::east_opt(n * 3600).unwrap()
}

fn t(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn repo() -> RepoId {
    REPO.parse().unwrap()
}

fn example() -> LimitsStatus {
    serde_json::from_str(EXAMPLE).unwrap()
}

/// The example with these holds.
fn holding(holds: Vec<Hold>) -> LimitsStatus {
    LimitsStatus { holds, ..example() }
}

fn texts(lines: Vec<NowLine>) -> Vec<String> {
    lines.into_iter().map(|line| line.text).collect()
}

/// The design's other holds, with its numbers.
fn plan_hold(resets_at: Option<&str>, until: &str) -> Hold {
    Hold::Plan {
        program: AgentProgram::ClaudeCode,
        window: "five_hour".to_owned(),
        resets_at: resets_at.map(t),
        until: t(until),
    }
}

fn week_hold() -> Hold {
    Hold::TokensWeek {
        used: 50_200_000,
        budget: 50_000_000,
        until: t("2026-11-30T05:00:00Z"),
    }
}

fn day_hold() -> Hold {
    Hold::TokensDay {
        used: 5_100_000,
        budget: 5_000_000,
        until: t("2026-11-29T05:00:00Z"),
    }
}

fn disk_hold(repo_id: Option<RepoId>) -> Hold {
    Hold::Disk {
        repo_id,
        available_bytes: 8_804_682_957,
        min_free_gb: 10,
    }
}

fn memory_hold() -> Hold {
    Hold::Memory {
        available_bytes: 3_328_599_654,
        min_free_gb: 4,
    }
}

fn cpu_hold() -> Hold {
    Hold::Cpu {
        percent: 91.3,
        max_percent: 85,
    }
}

fn spacing_hold() -> Hold {
    Hold::Spacing {
        until: t("2026-11-28T15:05:00Z"),
    }
}

#[test]
fn numbers_read_as_the_design_shows_them() {
    for (bytes, text) in [
        (6_549_825_126, "6.1 GB"),
        (17_179_869_184, "16 GB"),
        (128_849_018_880, "120 GB"),
        (8_804_682_957, "8.2 GB"),
        (3_328_599_654, "3.1 GB"),
        (0, "0 GB"),
        (10_694_000_000, "10 GB"),
    ] {
        assert_eq!(gb_text(bytes), text, "{bytes}");
    }
    for (n, text) in [
        (3_200_000, "3.2M"),
        (18_900_000, "18.9M"),
        (5_000_000_000, "5B"),
        (50_000_000, "50M"),
        (22_693, "22.7K"),
        (999_949, "999.9K"),
        (999_950, "1M"),
        (1_000, "1K"),
        (999, "999"),
        (950, "950"),
        (0, "0"),
        // B is the largest unit: the largest budget the daemon takes.
        (1_000_000_000_000, "1000B"),
    ] {
        assert_eq!(tokens_text(n), text, "{n}");
    }
    assert_eq!(
        (cost_text(41.2), cost_text(212.0)),
        ("$41.20".into(), "$212.00".into())
    );
    assert_eq!(
        (percent_text(91.3), percent_text(42.0)),
        ("91%".into(), "42%".into())
    );
}

#[test]
fn readings_beside_a_limit_round_toward_the_side_they_are_on() {
    // Free space rounds down, and the design's byte counts, each the nearest
    // to its tenth, keep their text.
    for (bytes, text) in [
        (6_549_825_126, "6.1 GB"),
        (8_804_682_957, "8.2 GB"),
        (3_328_599_654, "3.1 GB"),
        (17_179_869_184, "16 GB"),
        (85_899_345_920, "80 GB"),
        (128_849_018_880, "120 GB"),
        (0, "0 GB"),
        (4_262_755_041, "3.9 GB"),
        (4 * GIB - 1, "3.9 GB"),
        (4 * GIB, "4 GB"),
        (10_694_468_567, "9.9 GB"),
        (10 * GIB - 1, "9.9 GB"),
        (10 * GIB, "10 GB"),
        (11 * GIB - 1, "10 GB"),
    ] {
        assert_eq!(free_gb_text(bytes), text, "{bytes}");
    }
    // Tokens used round down.
    for (n, text) in [
        (3_200_000, "3.2M"),
        (18_900_000, "18.9M"),
        (4_960_000, "4.9M"),
        (4_999_999, "4.9M"),
        (5_000_000, "5M"),
        (999_999, "999.9K"),
        (1_000_000, "1M"),
        (22_693, "22.6K"),
        (950, "950"),
        (0, "0"),
    ] {
        assert_eq!(used_tokens_text(n, None), text, "{n}");
    }
    // Beside a budget, tokens used read on the side of its text they are
    // on: once the budget is reached at least the budget's own text, and
    // below it while it is not. A budget Settings offers is a whole tenth
    // of its unit, where rounding down is enough.
    for (n, budget, text, budget_text) in [
        (3_200_000, 5_000_000, "3.2M", "5M"),
        (4_960_000, 5_000_000, "4.9M", "5M"),
        (5_000_000, 5_000_000, "5M", "5M"),
        (5_160_000, 5_000_000, "5.1M", "5M"),
        // A budget set through the API, read to the nearest tenth.
        (7_560_000, 7_560_000, "7.6M", "7.6M"),
        (7_570_000, 7_560_000, "7.6M", "7.6M"),
        (7_559_999, 7_560_000, "7.5M", "7.6M"),
        (7_540_000, 7_540_000, "7.5M", "7.5M"),
        (7_530_000, 7_540_000, "7.4M", "7.5M"),
        (7_539_999, 7_540_000, "7.4M", "7.5M"),
        (7_490_000, 7_540_000, "7.4M", "7.5M"),
        // Across a unit.
        (999_970, 999_960, "1M", "1M"),
        (999_950, 999_960, "999.9K", "1M"),
        (1_020_000, 1_040_000, "999.9K", "1M"),
        (1_040_000, 1_040_000, "1M", "1M"),
    ] {
        assert_eq!(
            (
                used_tokens_text(n, Some(budget)).as_str(),
                tokens_text(budget).as_str()
            ),
            (text, budget_text),
            "{n} of {budget}"
        );
    }
    // CPU use reads on the side of its limit it is on.
    for (percent, max, text) in [
        (91.3, Some(85), "91%"),
        (85.3, Some(85), "86%"),
        (85.6, Some(85), "86%"),
        (85.0, Some(85), "85%"),
        (84.6, Some(85), "85%"),
        (84.4, Some(85), "84%"),
        (42.0, None, "42%"),
        (85.3, None, "85%"),
    ] {
        assert_eq!(cpu_text(percent, max), text, "{percent} {max:?}");
    }
}

/// `at_text` of `at`, read at `now` in `now`'s offset.
fn at(at: &str, now: &str) -> String {
    let (now, zone) = local(now);
    at_text(t(at), now, &zone)
}

/// `moment_text` of `at`, read at `now` in `now`'s offset.
fn moment(at: &str, now: &str) -> String {
    let (now, zone) = local(now);
    moment_text(t(at), now, &zone)
}

#[test]
fn times_read_in_the_apps_zone_today_or_on_another_day() {
    assert_eq!(at("2026-11-28T17:40:00Z", NOW), "at 12:40 PM");
    // The last second of today, and the midnight that ends it.
    assert_eq!(at("2026-11-29T04:59:59Z", NOW), "at 11:59 PM");
    assert_eq!(at("2026-11-29T05:00:00Z", NOW), "at 12:00 AM");
    // After that midnight, another day.
    assert_eq!(at("2026-11-29T05:00:01Z", NOW), "on Nov 29 at 12:00 AM");
    assert_eq!(at("2026-11-30T05:00:00Z", NOW), "on Nov 30 at 12:00 AM");
    // A day before today is another day too.
    assert_eq!(at("2026-11-27T17:40:00Z", NOW), "on Nov 27 at 12:40 PM");
    assert_eq!(at("2026-11-28T04:59:59Z", NOW), "on Nov 27 at 11:59 PM");
    assert_eq!(moment("2026-11-28T17:40:00Z", NOW), "12:40 PM");
    assert_eq!(moment("2026-11-30T05:00:00Z", NOW), "Nov 30 at 12:00 AM");
    assert_eq!(moment("2026-11-27T17:40:00Z", NOW), "Nov 27 at 12:40 PM");
    // West of UTC late in the evening, when UTC is on the next day already.
    assert_eq!(at("2026-11-29T03:30:00Z", NOW), "at 10:30 PM");

    // East of UTC: the reset at 15:00 UTC is the midnight that ends the day.
    let east = "2026-11-28T23:30:00+09:00";
    assert_eq!(at("2026-11-28T15:00:00Z", east), "at 12:00 AM");
    assert_eq!(at("2026-11-28T15:00:01Z", east), "on Nov 29 at 12:00 AM");
    // East of UTC in the morning, when UTC is still on the day before.
    let morning = "2026-11-29T08:00:00+09:00";
    assert_eq!(at("2026-11-29T05:00:00Z", morning), "at 2:00 PM");
    assert_eq!(at("2026-11-28T14:00:00Z", morning), "on Nov 28 at 11:00 PM");
    assert_eq!(moment("2026-11-29T15:00:00Z", morning), "12:00 AM");
}

#[test]
fn a_moment_that_has_passed_reads_with_its_date() {
    // A queued intent's reason reads the last status the app has, also
    // while it is not connected, so a hold's time can have passed. Earlier
    // today reads with its date, as an earlier day does.
    assert_eq!(at("2026-11-28T14:00:00Z", NOW), "on Nov 28 at 9:00 AM");
    assert_eq!(moment("2026-11-28T15:04:04Z", NOW), "Nov 28 at 10:04 AM");
    assert_eq!(moment("2026-11-28T05:00:00Z", NOW), "Nov 28 at 12:00 AM");
    // Now itself is not past.
    assert_eq!(moment("2026-11-28T15:04:05Z", NOW), "10:04 AM");

    // A day hold read on Sunday morning: its end is the midnight that began
    // the day, never "at 12:00 AM", which reads as tonight's.
    let (sunday, zone) = local("2026-11-29T08:00:00-05:00");
    assert_eq!(
        hold_reason(&day_hold(), sunday, &zone),
        "Waiting: today's token budget (5M) is used. A new day starts on Nov 29 at 12:00 AM."
    );
    // The plan's reset and the time the queue tries again the same way.
    let (later, zone) = local("2026-11-28T13:00:00-05:00");
    assert_eq!(
        hold_reason(
            &plan_hold(Some("2026-11-28T17:40:00Z"), "2026-11-28T17:40:00Z"),
            later,
            &zone
        ),
        "Waiting: the plan's usage limit is reached. It resets on Nov 28 at 12:40 PM."
    );
    assert_eq!(
        hold_reason(&plan_hold(None, "2026-11-28T17:40:00Z"), later, &zone),
        "Waiting: the plan's usage limit is reached. The queue tries again on Nov 28 at 12:40 PM."
    );
}

#[test]
fn a_time_across_a_clock_change_reads_its_own_hour() {
    let week_until = |until: &str| Hold::TokensWeek {
        used: 50_200_000,
        budget: 50_000_000,
        until: t(until),
    };

    // Clocks go back an hour at 2:00 AM on Sunday, Nov 1 (06:00 UTC). Read
    // at 10:00 AM on the Saturday before, the week ends at Monday's
    // midnight, which the Saturday's offset alone reads as 1:00 AM.
    let back = Changing {
        before: hours(-4),
        after: hours(-5),
        change: t("2026-11-01T06:00:00Z"),
    };
    let saturday = t("2026-10-31T14:00:00Z");
    assert_eq!(
        hold_reason(&week_until("2026-11-02T05:00:00Z"), saturday, &back),
        "Waiting: this week's token budget (50M) is used. A new week starts on Nov 2 at 12:00 AM."
    );
    assert_eq!(
        at_text(t("2026-11-02T05:00:00Z"), saturday, &hours(-4)),
        "on Nov 2 at 1:00 AM"
    );
    // On the day itself, before and after the change.
    let early = t("2026-11-01T04:30:00Z");
    assert_eq!(moment_text(early, early, &back), "12:30 AM");
    assert_eq!(
        moment_text(t("2026-11-01T06:30:00Z"), early, &back),
        "1:30 AM"
    );
    assert_eq!(
        at_text(t("2026-11-02T05:00:00Z"), early, &back),
        "at 12:00 AM"
    );

    // Clocks go forward an hour at 2:00 AM on Sunday, Mar 8 (07:00 UTC).
    // The Saturday's offset alone reads Monday's midnight as Sunday 11:00 PM.
    let forward = Changing {
        before: hours(-5),
        after: hours(-4),
        change: t("2026-03-08T07:00:00Z"),
    };
    let saturday = t("2026-03-07T15:00:00Z");
    assert_eq!(
        hold_reason(&week_until("2026-03-09T04:00:00Z"), saturday, &forward),
        "Waiting: this week's token budget (50M) is used. A new week starts on Mar 9 at 12:00 AM."
    );
    assert_eq!(
        at_text(t("2026-03-09T04:00:00Z"), saturday, &hours(-5)),
        "on Mar 8 at 11:00 PM"
    );
    // The plan's reset in the `Now` block and a runtime's popover the same
    // way.
    let mut status = example();
    status.plan[0].resets_at = Some(t("2026-03-09T04:00:00Z"));
    status.plan[0].seen_at = saturday;
    assert_eq!(
        texts(now_lines(&status, &Limits::default(), saturday, &forward))[5],
        "5-hour window: 82% used, resets on Mar 9 at 12:00 AM, read just now"
    );
    let model = connected_with(
        Some(holding(vec![Hold::Plan {
            program: AgentProgram::ClaudeCode,
            window: "five_hour".to_owned(),
            resets_at: None,
            until: t("2026-03-09T04:00:00Z"),
        }])),
        true,
    );
    assert_eq!(
        runtime_info(&model, saturday, &forward).and_then(|info| info.held),
        Some("Queue held: the plan's limit is reached until Mar 9 at 12:00 AM".to_owned())
    );
}

#[test]
fn the_now_block_of_the_designs_example() {
    let limits = Limits {
        tokens_per_day: Some(5_000_000),
        ..Default::default()
    };
    let lines = now_lines(&example(), &limits, now(), &zone());
    let ids: Vec<&str> = lines.iter().map(|line| line.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "limits-now-cpu",
            "limits-now-memory",
            "limits-now-disk",
            "limits-now-day",
            "limits-now-week",
            "limits-now-plan-five_hour",
        ]
    );
    assert_eq!(
        texts(lines),
        [
            "CPU 91% over the last minute",
            "Memory 6.1 GB free of 16 GB",
            // The repository's 85_899_345_920, the least.
            "Disk 80 GB free",
            "Today: 3.2M of 5M tokens, est. $41.20, 57 runs",
            "This week: 18.9M tokens, est. $212.00, 301 runs",
            "5-hour window: 82% used, resets at 12:40 PM, read 12m ago",
        ]
    );

    // A day without a budget, and a week with one.
    let limits = Limits {
        tokens_per_week: Some(50_000_000),
        ..Default::default()
    };
    let lines = texts(now_lines(&example(), &limits, now(), &zone()));
    assert_eq!(
        lines[3..5],
        [
            "Today: 3.2M tokens, est. $41.20, 57 runs",
            "This week: 18.9M of 50M tokens, est. $212.00, 301 runs",
        ]
    );

    // The same window rejected.
    let mut rejected = example();
    rejected.plan[0].status = PlanStatus::Rejected;
    assert_eq!(
        texts(now_lines(&rejected, &Limits::default(), now(), &zone()))[5],
        "5-hour window: limit reached, resets at 12:40 PM, read 12m ago"
    );

    // The home alone.
    let mut home = example();
    home.machine.disks.truncate(1);
    assert_eq!(
        texts(now_lines(&home, &Limits::default(), now(), &zone()))[2],
        "Disk 120 GB free"
    );

    // One line per window, in the status's order.
    let mut two = example();
    two.plan.push(PlanWindow {
        program: AgentProgram::ClaudeCode,
        window: "seven_day_opus".to_owned(),
        status: PlanStatus::Allowed,
        utilization: Some(0.4),
        resets_at: Some(t("2026-11-30T05:00:00Z")),
        seen_at: t("2026-11-28T12:04:00Z"),
    });
    let lines = now_lines(&two, &Limits::default(), now(), &zone());
    assert_eq!(
        lines[5..]
            .iter()
            .map(|line| (line.id.as_str(), line.text.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                "limits-now-plan-five_hour",
                "5-hour window: 82% used, resets at 12:40 PM, read 12m ago"
            ),
            (
                "limits-now-plan-seven_day_opus",
                "7-day Opus window: 40% used, resets on Nov 30 at 12:00 AM, read 3h ago"
            ),
        ]
    );
}

#[test]
fn what_is_not_known_is_said_or_left_out() {
    let mut status = example();
    status.machine.cpu_percent = None;
    status.machine.memory = None;
    for disk in &mut status.machine.disks {
        disk.available_bytes = None;
        disk.total_bytes = None;
    }
    status.plan.clear();
    status.usage.day.cost_usd = None;
    status.usage.day.runs = 1;
    let lines = now_lines(&status, &Limits::default(), now(), &zone());
    assert_eq!(
        lines
            .iter()
            .map(|line| (line.id.as_str(), line.text.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                "limits-now-cpu",
                "CPU use cannot be read on this machine, so its limit is not applied."
            ),
            (
                "limits-now-memory",
                "Memory cannot be read on this machine, so its limit is not applied."
            ),
            (
                "limits-now-disk",
                "Disk space cannot be read on this machine, so its limit is not applied."
            ),
            ("limits-now-day", "Today: 3.2M tokens, 1 run"),
            (
                "limits-now-week",
                "This week: 18.9M tokens, est. $212.00, 301 runs"
            ),
            ("limits-now-plan", PLAN_NOT_KNOWN),
        ]
    );

    // A disk without a reading is passed over for one with a reading.
    let mut one = example();
    one.machine.disks[0].available_bytes = None;
    assert_eq!(
        texts(now_lines(&one, &Limits::default(), now(), &zone()))[2],
        "Disk 80 GB free"
    );
    let mut one = example();
    one.machine.disks[1].available_bytes = None;
    assert_eq!(
        texts(now_lines(&one, &Limits::default(), now(), &zone()))[2],
        "Disk 120 GB free"
    );

    // No memory free, with some used, is a reading.
    status.machine.memory = Some(MemoryReading {
        available_bytes: 0,
        total_bytes: 17_179_869_184,
    });
    assert_eq!(
        texts(now_lines(&status, &Limits::default(), now(), &zone()))[1],
        "Memory 0 GB free of 16 GB"
    );

    // A window says only what it knows, and always when it was read.
    let window = |status, utilization, resets_at: Option<&str>, ago| PlanWindow {
        program: AgentProgram::ClaudeCode,
        window: "seven_day".to_owned(),
        status,
        utilization,
        resets_at: resets_at.map(t),
        seen_at: now() - ago,
    };
    for (window, text) in [
        (
            window(PlanStatus::Allowed, None, None, Duration::seconds(30)),
            "7-day window: read just now",
        ),
        (
            window(
                PlanStatus::AllowedWarning,
                None,
                Some("2026-11-30T05:00:00Z"),
                Duration::seconds(59),
            ),
            "7-day window: resets on Nov 30 at 12:00 AM, read just now",
        ),
        (
            window(PlanStatus::Allowed, Some(0.0), None, Duration::minutes(1)),
            "7-day window: 0% used, read 1m ago",
        ),
        (
            window(PlanStatus::Rejected, None, None, Duration::hours(2)),
            "7-day window: limit reached, read 2h ago",
        ),
    ] {
        status.plan = vec![window];
        let lines = now_lines(&status, &Limits::default(), now(), &zone());
        assert_eq!(
            (lines[5].id.as_str(), lines[5].text.as_str()),
            ("limits-now-plan-seven_day", text)
        );
    }
}

#[test]
fn window_names() {
    for (name, text) in [
        ("five_hour", "5-hour window"),
        ("seven_day", "7-day window"),
        ("seven_day_opus", "7-day Opus window"),
        ("seven_day_sonnet", "7-day Sonnet window"),
        ("overage", "Extra usage"),
        ("unknown", "Plan"),
        ("team_monthly", "team monthly"),
    ] {
        assert_eq!(window_name(name), text);
    }
}

#[test]
fn each_hold_has_its_sentence() {
    for (hold, sentence) in [
        (
            plan_hold(Some("2026-11-28T17:40:00Z"), "2026-11-28T17:40:00Z"),
            "Waiting: the plan's usage limit is reached. It resets at 12:40 PM.",
        ),
        (
            plan_hold(None, "2026-11-28T17:40:00Z"),
            "Waiting: the plan's usage limit is reached. The queue tries again at 12:40 PM.",
        ),
        (
            plan_hold(Some("2026-11-30T05:00:00Z"), "2026-11-30T05:00:00Z"),
            "Waiting: the plan's usage limit is reached. It resets on Nov 30 at 12:00 AM.",
        ),
        (
            week_hold(),
            "Waiting: this week's token budget (50M) is used. A new week starts on Nov 30 at \
             12:00 AM.",
        ),
        (
            day_hold(),
            "Waiting: today's token budget (5M) is used. A new day starts at 12:00 AM.",
        ),
        (
            disk_hold(None),
            "Waiting: 8.2 GB of disk space is free where SmithAgents keeps its data. The limit \
             is 10 GB.",
        ),
        (
            disk_hold(Some(repo())),
            "Waiting: 8.2 GB of disk space is free where this repository is. The limit is 10 GB.",
        ),
        (
            memory_hold(),
            "Waiting: 3.1 GB of memory is free. The limit is 4 GB.",
        ),
        (cpu_hold(), "Waiting: CPU use is at 91%. The limit is 85%."),
        (
            spacing_hold(),
            "Waiting: measuring the machine before the next agent starts.",
        ),
    ] {
        assert_eq!(hold_reason(&hold, now(), &zone()), sentence, "{hold:?}");
    }
}

#[test]
fn an_intent_is_held_by_a_hold_on_every_intent_or_by_its_repositorys_disk() {
    let other = RepoId::new();
    assert_eq!(
        hold_for(
            &holding(vec![disk_hold(Some(other)), memory_hold(), spacing_hold()]),
            repo()
        ),
        Some(&memory_hold())
    );
    assert_eq!(
        hold_for(&holding(vec![disk_hold(Some(other))]), repo()),
        None
    );
    assert_eq!(hold_for(&holding(vec![]), repo()), None);
    assert_eq!(
        hold_for(&holding(vec![disk_hold(None)]), repo()),
        Some(&disk_hold(None))
    );
    // The daemon lists spacing before the repositories' disks: the disk is
    // the reason (the first in the list would be spacing), and spacing only
    // when nothing else applies.
    let status = holding(vec![spacing_hold(), disk_hold(Some(repo()))]);
    let hold = hold_for(&status, repo());
    assert_eq!(hold, Some(&disk_hold(Some(repo()))));
    assert_eq!(
        hold_reason(hold.unwrap(), now(), &zone()),
        "Waiting: 8.2 GB of disk space is free where this repository is. The limit is 10 GB."
    );
    assert_eq!(
        hold_for(
            &holding(vec![
                spacing_hold(),
                disk_hold(Some(other)),
                disk_hold(Some(repo()))
            ]),
            repo()
        ),
        Some(&disk_hold(Some(repo())))
    );
    assert_eq!(
        hold_for(
            &holding(vec![spacing_hold(), disk_hold(Some(other))]),
            repo()
        ),
        Some(&spacing_hold())
    );
}

/// A connected model with one intent, Queued or not, and `status` loaded.
fn connected_with(status: Option<LimitsStatus>, queued: bool) -> ShellModel {
    let state = if queued {
        IntentState::Queued
    } else {
        IntentState::Sent
    };
    let mut model = model_with(vec![intent("me", state, Phase::Review)], vec![], vec![]);
    if let Some(status) = status {
        model.apply(Action::LimitsLoaded(status));
    }
    model
}

/// What a runtime's popover says, `held` and `readings` as given.
fn info(held: Option<&str>, readings: &[&str]) -> Option<RuntimeInfoVm> {
    Some(RuntimeInfoVm {
        held: held.map(str::to_owned),
        readings: readings.iter().map(|&reading| reading.to_owned()).collect(),
    })
}

/// The example's machine, as a runtime's popover reads it (the least free
/// disk).
const READINGS: [&str; 3] = ["CPU 91%", "Memory 6.1 GB free", "Disk 80 GB free"];

#[test]
fn a_runtimes_info_holds_the_hold_first_and_then_what_the_machine_reads() {
    // Nothing queued: the machine alone.
    let free = runtime_info(&connected_with(Some(example()), false), now(), &zone());
    assert_eq!(free, info(None, &READINGS));
    assert_eq!(
        free.unwrap().text(),
        "CPU 91%, Memory 6.1 GB free, Disk 80 GB free"
    );
    // Queued under a hold on every intent: the hold, and the machine still.
    let held = runtime_info(&connected_with(Some(example()), true), now(), &zone());
    assert_eq!(held, info(Some("Queue held: CPU use is at 91%"), &READINGS));
    assert_eq!(
        held.unwrap().text(),
        "Queue held: CPU use is at 91%, CPU 91%, Memory 6.1 GB free, Disk 80 GB free"
    );

    for (hold, text) in [
        (
            plan_hold(None, "2026-11-28T17:40:00Z"),
            "Queue held: the plan's limit is reached until 12:40 PM",
        ),
        (
            plan_hold(Some("2026-11-30T05:00:00Z"), "2026-11-30T05:00:00Z"),
            "Queue held: the plan's limit is reached until Nov 30 at 12:00 AM",
        ),
        (week_hold(), "Queue held: this week's token budget is used"),
        (day_hold(), "Queue held: today's token budget is used"),
        (disk_hold(None), "Queue held: 8.2 GB of disk space is free"),
        (memory_hold(), "Queue held: 3.1 GB of memory is free"),
        (cpu_hold(), "Queue held: CPU use is at 91%"),
    ] {
        let model = connected_with(Some(holding(vec![hold, cpu_hold()])), true);
        assert_eq!(
            runtime_info(&model, now(), &zone()),
            info(Some(text), &READINGS),
            "{text}"
        );
    }

    // Spacing and a repository's disk are passed over for the first hold
    // after them, and alone hold nothing the popover says.
    let model = connected_with(
        Some(holding(vec![
            spacing_hold(),
            disk_hold(Some(repo())),
            memory_hold(),
        ])),
        true,
    );
    assert_eq!(
        runtime_info(&model, now(), &zone()),
        info(Some("Queue held: 3.1 GB of memory is free"), &READINGS)
    );
    for holds in [
        vec![spacing_hold()],
        vec![disk_hold(Some(repo()))],
        vec![spacing_hold(), disk_hold(Some(repo()))],
    ] {
        let model = connected_with(Some(holding(holds)), true);
        assert_eq!(runtime_info(&model, now(), &zone()), info(None, &READINGS));
    }
    // A hold on every intent with nothing queued holds nothing yet.
    assert_eq!(
        runtime_info(
            &connected_with(Some(holding(vec![memory_hold()])), false),
            now(),
            &zone()
        ),
        info(None, &READINGS)
    );

    // A number that is not available is left out; with none, no reading,
    // and the hold alone.
    let mut status = holding(vec![]);
    status.machine.memory = None;
    assert_eq!(
        runtime_info(&connected_with(Some(status.clone()), true), now(), &zone()),
        info(None, &["CPU 91%", "Disk 80 GB free"])
    );
    status.machine.cpu_percent = None;
    for disk in &mut status.machine.disks {
        disk.available_bytes = None;
    }
    assert_eq!(
        runtime_info(&connected_with(Some(status.clone()), true), now(), &zone()),
        info(None, &[])
    );
    status.holds = vec![cpu_hold()];
    let unread = runtime_info(&connected_with(Some(status), true), now(), &zone());
    assert_eq!(unread, info(Some("Queue held: CPU use is at 91%"), &[]));
    assert_eq!(unread.unwrap().text(), "Queue held: CPU use is at 91%");

    // Not connected, or no status yet: nothing.
    let mut model = connected_with(Some(example()), true);
    model.apply(Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(runtime_info(&model, now(), &zone()), None);
    assert_eq!(
        runtime_info(&connected_with(None, true), now(), &zone()),
        None
    );
    assert_eq!(NO_READINGS_TEXT, "No readings yet.");
}

#[test]
fn the_settings_controls_offer_the_designs_values() {
    assert_eq!(
        (LIMITS_CAPTION, NOW_CAPTION),
        ("Hold the queue while", "Now")
    );
    assert_eq!(
        LIMITS_HELP,
        "Limits hold queued intents only. A turn that is running is never stopped, and agents \
         you start yourself never wait. CPU use is averaged over the last minute. With a machine \
         limit or the plan limit on, queued intents start at least a minute apart."
    );
    assert_eq!(
        BUDGETS_HELP,
        "Counts input, output and cache-write tokens of every turn and polish run. Cache reads \
         are not counted. A day starts at midnight and a week on Monday, by the clock of the \
         machine the daemon runs on."
    );
    assert_eq!(
        PLAN_NOT_KNOWN,
        "Plan usage: not known yet. The agent reports it with each turn."
    );

    assert_eq!(
        LimitField::ALL.map(LimitField::label),
        [
            "CPU use is above",
            "Free memory is below",
            "Free disk space is below",
            "Tokens used today reach",
            "Tokens used this week reach",
            "The plan's limit is reached"
        ]
    );
    assert_eq!(
        LimitField::ALL.map(LimitField::id),
        [
            "limit-cpu",
            "limit-memory",
            "limit-disk",
            "limit-tokens-day",
            "limit-tokens-week",
            "limit-plan"
        ]
    );
    let offered = |field: LimitField| {
        field
            .offered()
            .iter()
            .map(|value| field.value_label(Some(*value)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        offered(LimitField::Cpu),
        ["50%", "60%", "70%", "80%", "90%", "95%"]
    );
    assert_eq!(
        offered(LimitField::Memory),
        ["1 GB", "2 GB", "4 GB", "8 GB", "16 GB", "32 GB"]
    );
    assert_eq!(
        offered(LimitField::Disk),
        ["1 GB", "2 GB", "5 GB", "10 GB", "20 GB", "50 GB", "100 GB"]
    );
    for tokens in [LimitField::TokensDay, LimitField::TokensWeek] {
        assert_eq!(
            offered(tokens),
            ["1M", "2M", "5M", "10M", "20M", "50M", "100M", "200M", "500M", "1B", "2B", "5B"]
        );
    }
    assert_eq!(offered(LimitField::Plan), ["On"]);
    for field in LimitField::ALL {
        assert_eq!(field.value_label(None), "Off", "{field:?}");
    }
    // Stored values that are not offered read as they are.
    assert_eq!(LimitField::Cpu.value_label(Some(85)), "85%");
    assert_eq!(LimitField::Disk.value_label(Some(15)), "15 GB");
    assert_eq!(LimitField::TokensWeek.value_label(Some(7_500_000)), "7.5M");

    let l = Limits {
        memory_min_free_gb: Some(8),
        hold_on_plan_limit: true,
        ..Default::default()
    };
    assert_eq!(
        LimitField::Cpu.with(&l, Some(80)),
        Limits {
            cpu_max_percent: Some(80),
            ..l.clone()
        }
    );
    assert_eq!(
        LimitField::Memory.with(&l, None),
        Limits {
            memory_min_free_gb: None,
            ..l.clone()
        }
    );
    assert_eq!(
        LimitField::Disk.with(&l, Some(10)),
        Limits {
            disk_min_free_gb: Some(10),
            ..l.clone()
        }
    );
    assert_eq!(
        LimitField::TokensDay.with(&l, Some(5_000_000)),
        Limits {
            tokens_per_day: Some(5_000_000),
            ..l.clone()
        }
    );
    assert_eq!(
        LimitField::TokensWeek.with(&l, Some(50_000_000)),
        Limits {
            tokens_per_week: Some(50_000_000),
            ..l.clone()
        }
    );
    assert_eq!(
        LimitField::Plan.with(&l, None),
        Limits {
            hold_on_plan_limit: false,
            ..l.clone()
        }
    );
    assert_eq!(
        LimitField::Plan.with(&Limits::default(), Some(1)),
        Limits {
            hold_on_plan_limit: true,
            ..Default::default()
        }
    );
    assert_eq!(
        (
            LimitField::Plan.value(&l),
            LimitField::Disk.value(&l),
            LimitField::Memory.value(&l)
        ),
        (Some(1), None, Some(8))
    );
    // What `with` sets, `value` reads back, for every field and value.
    for field in LimitField::ALL {
        for &value in field.offered() {
            assert_eq!(field.value(&field.with(&l, Some(value))), Some(value));
        }
        assert_eq!(field.value(&field.with(&l, None)), None, "{field:?}");
    }
}

#[test]
fn a_crossed_limit_never_reads_as_met() {
    // 3.97 GB of memory free under a limit of 4, 9.96 GB of disk under 10,
    // CPU at 85.3% over 85.
    let memory = Hold::Memory {
        available_bytes: 4_262_755_041,
        min_free_gb: 4,
    };
    let disk = Hold::Disk {
        repo_id: None,
        available_bytes: 10_694_468_567,
        min_free_gb: 10,
    };
    let cpu = Hold::Cpu {
        percent: 85.3,
        max_percent: 85,
    };
    for (hold, sentence, held) in [
        (
            &memory,
            "Waiting: 3.9 GB of memory is free. The limit is 4 GB.",
            "Queue held: 3.9 GB of memory is free",
        ),
        (
            &disk,
            "Waiting: 9.9 GB of disk space is free where SmithAgents keeps its data. The limit \
             is 10 GB.",
            "Queue held: 9.9 GB of disk space is free",
        ),
        (
            &cpu,
            "Waiting: CPU use is at 86%. The limit is 85%.",
            "Queue held: CPU use is at 86%",
        ),
        // Away from the limit, the nearest percent, as the design shows it.
        (
            &cpu_hold(),
            "Waiting: CPU use is at 91%. The limit is 85%.",
            "Queue held: CPU use is at 91%",
        ),
    ] {
        assert_eq!(hold_reason(hold, now(), &zone()), sentence);
        let model = connected_with(Some(holding(vec![hold.clone()])), true);
        assert_eq!(
            runtime_info(&model, now(), &zone()).and_then(|info| info.held),
            Some(held.to_owned())
        );
    }
    // A byte under the limit is under it.
    let memory = Hold::Memory {
        available_bytes: 4 * GIB - 1,
        min_free_gb: 4,
    };
    assert_eq!(
        hold_reason(&memory, now(), &zone()),
        "Waiting: 3.9 GB of memory is free. The limit is 4 GB."
    );

    // The `Now` block, under the limits and on them.
    let limits = Limits {
        cpu_max_percent: Some(85),
        memory_min_free_gb: Some(4),
        disk_min_free_gb: Some(10),
        tokens_per_day: Some(5_000_000),
        ..Default::default()
    };
    let reading = |cpu: f64, memory: u64, disk: u64, tokens: u64| {
        let mut status = holding(vec![]);
        status.machine.cpu_percent = Some(cpu);
        status.machine.memory = Some(MemoryReading {
            available_bytes: memory,
            total_bytes: 16 * GIB,
        });
        status.machine.disks.truncate(1);
        status.machine.disks[0].available_bytes = Some(disk);
        status.usage.day.counted_tokens = tokens;
        status
    };
    let block = |status: &LimitsStatus, limits: &Limits| {
        texts(now_lines(status, limits, now(), &zone()))[..4].to_vec()
    };
    // A runtime's popover reads the numbers as Settings does, against the
    // limits the model has.
    let bar = |status: &LimitsStatus, limits: &Limits| {
        let mut model = connected_with(Some(status.clone()), false);
        model.apply(Action::AgentDefaultsLoaded(AgentDefaults {
            queue_limit: None,
            limits: limits.clone(),
            ..AgentDefaults::default()
        }));
        runtime_info(&model, now(), &zone()).map(|info| info.text())
    };
    let under = reading(85.3, 4_262_755_041, 10_694_468_567, 4_960_000);
    assert_eq!(
        block(&under, &limits),
        [
            "CPU 86% over the last minute",
            "Memory 3.9 GB free of 16 GB",
            "Disk 9.9 GB free",
            "Today: 4.9M of 5M tokens, est. $41.20, 57 runs",
        ]
    );
    assert_eq!(
        bar(&under, &limits).as_deref(),
        Some("CPU 86%, Memory 3.9 GB free, Disk 9.9 GB free")
    );
    let on = reading(85.0, 4 * GIB, 10 * GIB, 5_000_000);
    assert_eq!(
        block(&on, &limits),
        [
            "CPU 85% over the last minute",
            "Memory 4 GB free of 16 GB",
            "Disk 10 GB free",
            "Today: 5M of 5M tokens, est. $41.20, 57 runs",
        ]
    );
    assert_eq!(
        bar(&on, &limits).as_deref(),
        Some("CPU 85%, Memory 4 GB free, Disk 10 GB free")
    );
    // CPU well over its limit reads the nearest percent, in Settings and in
    // a runtime's popover alike.
    let over = reading(91.3, 4 * GIB, 10 * GIB, 5_000_000);
    assert_eq!(block(&over, &limits)[0], "CPU 91% over the last minute");
    assert_eq!(
        bar(&over, &limits).as_deref(),
        Some("CPU 91%, Memory 4 GB free, Disk 10 GB free")
    );
    // CPU just under its limit never reads above it; with no limit, the
    // nearest percent.
    let just_under = reading(85.4, 4 * GIB, 10 * GIB, 5_000_000);
    let near = reading(84.6, 4 * GIB, 10 * GIB, 5_000_000);
    assert_eq!(block(&near, &limits)[0], "CPU 85% over the last minute");
    assert_eq!(
        block(&just_under, &Limits::default())[0],
        "CPU 85% over the last minute"
    );
    let limit_86 = Limits {
        cpu_max_percent: Some(86),
        ..Default::default()
    };
    assert_eq!(
        block(&reading(85.6, GIB, GIB, 0), &limit_86)[0],
        "CPU 86% over the last minute"
    );
    assert_eq!(
        block(&reading(86.4, GIB, GIB, 0), &limit_86)[0],
        "CPU 87% over the last minute"
    );
    // A budget set through the API that is no whole tenth of its unit: a
    // count that has reached it never reads under it, nor one under it as
    // reaching it.
    let budget = |tokens| Limits {
        tokens_per_day: Some(tokens),
        ..Default::default()
    };
    assert_eq!(
        block(&reading(42.0, GIB, GIB, 7_570_000), &budget(7_560_000))[3],
        "Today: 7.6M of 7.6M tokens, est. $41.20, 57 runs"
    );
    assert_eq!(
        block(&reading(42.0, GIB, GIB, 7_530_000), &budget(7_540_000))[3],
        "Today: 7.4M of 7.5M tokens, est. $41.20, 57 runs"
    );
}

// ---- A program held for its sign-in -------------------------------------------

/// The sign-ins overview with Claude Code held for `reason` (and agy and
/// Codex, which hold nothing).
fn claude_held(reason: SignInHoldReason) -> SignInsOverview {
    let mut overview = common::sign_ins::overview(15);
    overview.sign_ins.push(common::sign_ins::held(
        common::sign_ins::claude_row(SignInChoice::Machine, &[]),
        reason,
    ));
    overview
}

/// A connected model with one Queued intent of `program` (the runtime's
/// default when `None`), the plan holding the queue, the defaults' program
/// Claude Code, and `sign_ins` loaded when given.
fn queued_for(
    program: Option<AgentProgram>,
    sign_ins: Option<SignInsOverview>,
    limits: bool,
) -> ShellModel {
    let mut queued = intent("me", IntentState::Queued, Phase::Review);
    queued.program = program;
    let mut model = model_with(vec![queued], vec![], vec![]);
    model.apply(Action::AgentDefaultsLoaded(AgentDefaults::default()));
    if limits {
        model.apply(Action::LimitsLoaded(holding(vec![plan_hold(
            None,
            "2026-11-28T17:40:00Z",
        )])));
    }
    if let Some(overview) = sign_ins {
        model.apply(Action::SignInsLoaded(overview));
    }
    model
}

const PLAN_HELD: &str = "Queue held: the plan's limit is reached until 12:40 PM";

fn held_text(model: &ShellModel) -> Option<String> {
    runtime_info(model, now(), &zone()).and_then(|info| info.held)
}

#[test]
fn a_sign_in_hold_comes_before_a_limits_hold_while_its_intent_waits() {
    for (reason, text) in [
        (
            SignInHoldReason::SignedOut,
            "Queue held: Claude Code is not signed in",
        ),
        (
            SignInHoldReason::Gone,
            "Queue held: Claude Code is not signed in",
        ),
        (
            SignInHoldReason::Refused,
            "Queue held: Claude Code's sign-in was refused",
        ),
        (
            SignInHoldReason::AccountOnHold,
            "Queue held: Claude Code's sign-in was refused",
        ),
        (
            SignInHoldReason::Organization,
            "Queue held: Claude Code's sign-in was refused",
        ),
        (
            SignInHoldReason::OtherSignIn,
            "Queue held: Claude Code uses another sign-in",
        ),
    ] {
        let model = queued_for(None, Some(claude_held(reason)), true);
        assert_eq!(held_text(&model).as_deref(), Some(text), "{reason:?}");
    }
    // E1's own holds are not a sign-in's: the plan's text stays.
    for reason in [SignInHoldReason::Limit, SignInHoldReason::Failing] {
        let model = queued_for(None, Some(claude_held(reason)), true);
        assert_eq!(held_text(&model).as_deref(), Some(PLAN_HELD), "{reason:?}");
    }
    // The program of the queued intent decides: Codex's intent is not held
    // by Claude Code's sign-in, and a program that is chosen explicitly is
    // held by its own.
    let held = claude_held(SignInHoldReason::SignedOut);
    let codex = queued_for(Some(AgentProgram::Codex), Some(held.clone()), true);
    assert_eq!(held_text(&codex).as_deref(), Some(PLAN_HELD));
    let claude = queued_for(Some(AgentProgram::ClaudeCode), Some(held.clone()), true);
    assert_eq!(
        held_text(&claude).as_deref(),
        Some("Queue held: Claude Code is not signed in")
    );
    // No Queued intent: nothing is held.
    let mut sent = queued_for(None, Some(held.clone()), true);
    sent.apply(Action::IntentsLoaded(vec![intent(
        "me",
        IntentState::Sent,
        Phase::Review,
    )]));
    assert_eq!(held_text(&sent), None);
}

#[test]
fn the_popover_answers_with_the_sign_ins_alone_or_with_the_limits_alone() {
    let held = claude_held(SignInHoldReason::SignedOut);
    // Limits unknown, sign-ins held, an intent queued: the hold, no readings.
    assert_eq!(
        runtime_info(&queued_for(None, Some(held.clone()), false), now(), &zone()),
        info(Some("Queue held: Claude Code is not signed in"), &[])
    );
    // Sign-ins known and nothing held: nothing to say, readings from the
    // limits only.
    let nothing = common::sign_ins::overview(15);
    assert_eq!(
        runtime_info(
            &queued_for(None, Some(nothing.clone()), false),
            now(),
            &zone()
        ),
        info(None, &[])
    );
    // Limits and sign-ins unknown: nothing, as before.
    assert_eq!(
        runtime_info(&queued_for(None, None, false), now(), &zone()),
        None
    );
    // Not connected: nothing, whatever is known.
    let mut model = queued_for(None, Some(held), true);
    model.apply(Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(runtime_info(&model, now(), &zone()), None);
    // The limits alone read as they did.
    assert_eq!(
        held_text(&queued_for(None, None, true)).as_deref(),
        Some(PLAN_HELD)
    );
}
