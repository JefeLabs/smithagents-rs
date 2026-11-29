//! The texts of the limits: every number and sentence Settings, the status
//! bar and a queued intent show about them, as pure functions of the status,
//! the limits and a fixed time.

mod common;

use chrono::{DateTime, Duration, FixedOffset, Utc};
use common::intents::{intent, model_with};
use smithagents_app::limits_vm::*;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_core::ids::RepoId;
use smithagents_core::intent::{IntentState, Phase};
use smithagents_core::limits::{Hold, Limits, LimitsStatus, MemoryReading, PlanStatus, PlanWindow};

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

fn local(text: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(text).unwrap()
}

fn now() -> DateTime<FixedOffset> {
    local(NOW)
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
fn times_read_in_the_apps_zone_today_or_on_another_day() {
    let now = now();
    assert_eq!(at_text(t("2026-11-28T17:40:00Z"), now), "at 12:40 PM");
    // The midnight that ends today.
    assert_eq!(at_text(t("2026-11-29T05:00:00Z"), now), "at 12:00 AM");
    assert_eq!(
        at_text(t("2026-11-29T05:00:01Z"), now),
        "on Nov 29 at 12:00 AM"
    );
    assert_eq!(
        at_text(t("2026-11-30T05:00:00Z"), now),
        "on Nov 30 at 12:00 AM"
    );
    assert_eq!(moment_text(t("2026-11-28T17:40:00Z"), now), "12:40 PM");
    assert_eq!(
        moment_text(t("2026-11-30T05:00:00Z"), now),
        "Nov 30 at 12:00 AM"
    );
    // West of UTC late in the evening, when UTC is on the next day already.
    assert_eq!(at_text(t("2026-11-29T03:30:00Z"), now), "at 10:30 PM");

    // East of UTC: the reset at 15:00 UTC is the midnight that ends the day.
    let east = local("2026-11-28T23:30:00+09:00");
    assert_eq!(at_text(t("2026-11-28T15:00:00Z"), east), "at 12:00 AM");
    assert_eq!(
        at_text(t("2026-11-28T15:00:01Z"), east),
        "on Nov 29 at 12:00 AM"
    );
    // East of UTC in the morning, when UTC is still on the day before.
    let morning = local("2026-11-29T08:00:00+09:00");
    assert_eq!(at_text(t("2026-11-29T05:00:00Z"), morning), "at 2:00 PM");
    assert_eq!(moment_text(t("2026-11-29T15:00:00Z"), morning), "12:00 AM");
}

#[test]
fn the_now_block_of_the_designs_example() {
    let limits = Limits {
        tokens_per_day: Some(5_000_000),
        ..Default::default()
    };
    let lines = now_lines(&example(), &limits, now());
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
    let lines = texts(now_lines(&example(), &limits, now()));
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
        texts(now_lines(&rejected, &Limits::default(), now()))[5],
        "5-hour window: limit reached, resets at 12:40 PM, read 12m ago"
    );

    // The home alone.
    let mut home = example();
    home.machine.disks.truncate(1);
    assert_eq!(
        texts(now_lines(&home, &Limits::default(), now()))[2],
        "Disk 120 GB free"
    );

    // One line per window, in the status's order.
    let mut two = example();
    two.plan.push(PlanWindow {
        window: "seven_day_opus".to_owned(),
        status: PlanStatus::Allowed,
        utilization: Some(0.4),
        resets_at: Some(t("2026-11-30T05:00:00Z")),
        seen_at: t("2026-11-28T12:04:00Z"),
    });
    let lines = now_lines(&two, &Limits::default(), now());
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
    let lines = now_lines(&status, &Limits::default(), now());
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
        texts(now_lines(&one, &Limits::default(), now()))[2],
        "Disk 80 GB free"
    );
    let mut one = example();
    one.machine.disks[1].available_bytes = None;
    assert_eq!(
        texts(now_lines(&one, &Limits::default(), now()))[2],
        "Disk 120 GB free"
    );

    // No memory free, with some used, is a reading.
    status.machine.memory = Some(MemoryReading {
        available_bytes: 0,
        total_bytes: 17_179_869_184,
    });
    assert_eq!(
        texts(now_lines(&status, &Limits::default(), now()))[1],
        "Memory 0 GB free of 16 GB"
    );

    // A window says only what it knows, and always when it was read.
    let window = |status, utilization, resets_at: Option<&str>, ago| PlanWindow {
        window: "seven_day".to_owned(),
        status,
        utilization,
        resets_at: resets_at.map(t),
        seen_at: now().with_timezone(&Utc) - ago,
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
        let lines = now_lines(&status, &Limits::default(), now());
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
        assert_eq!(hold_reason(&hold, now()), sentence, "{hold:?}");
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
    // the reason, and spacing only when nothing else applies.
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

fn zone(text: &str, held: bool) -> Option<LimitsZoneVm> {
    Some(LimitsZoneVm {
        text: text.to_owned(),
        held,
    })
}

#[test]
fn the_left_zone_shows_numbers_or_the_first_hold_on_every_intent() {
    const NUMBERS: &str = "CPU 91% · Memory 6.1 GB free · Disk 80 GB free";
    assert_eq!(
        limits_zone(&connected_with(Some(example()), true), now()),
        zone("Queue held: CPU use is at 91%", true)
    );
    assert_eq!(
        limits_zone(&connected_with(Some(example()), false), now()),
        zone(NUMBERS, false)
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
        assert_eq!(limits_zone(&model, now()), zone(text, true), "{text}");
    }

    // Spacing and a repository's disk are passed over for the first hold
    // after them, and alone show the numbers.
    let model = connected_with(
        Some(holding(vec![
            spacing_hold(),
            disk_hold(Some(repo())),
            memory_hold(),
        ])),
        true,
    );
    assert_eq!(
        limits_zone(&model, now()),
        zone("Queue held: 3.1 GB of memory is free", true)
    );
    for holds in [
        vec![spacing_hold()],
        vec![disk_hold(Some(repo()))],
        vec![spacing_hold(), disk_hold(Some(repo()))],
    ] {
        let model = connected_with(Some(holding(holds)), true);
        assert_eq!(limits_zone(&model, now()), zone(NUMBERS, false));
    }

    // A number that is not known is left out; with none, nothing to say.
    let mut status = holding(vec![]);
    status.machine.memory = None;
    assert_eq!(
        limits_zone(&connected_with(Some(status.clone()), true), now()),
        zone("CPU 91% · Disk 80 GB free", false)
    );
    status.machine.cpu_percent = None;
    for disk in &mut status.machine.disks {
        disk.available_bytes = None;
    }
    assert_eq!(
        limits_zone(&connected_with(Some(status), true), now()),
        None
    );

    // Not connected, or no status yet: nothing.
    let mut model = connected_with(Some(example()), true);
    model.apply(Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(limits_zone(&model, now()), None);
    assert_eq!(limits_zone(&connected_with(None, true), now()), None);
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
