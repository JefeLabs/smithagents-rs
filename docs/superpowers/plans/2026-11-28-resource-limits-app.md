# Resource and Usage Limits: the App — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The owner sets the limits in Settings → Limits, sees what the daemon measures under them and in the status bar, and reads on a queued intent which limit holds it.

**Architecture:** The link loads `GET /v1/limits` when it connects and then every 15 seconds while it is connected (the daemon publishes no event for the machine's numbers moving), and follows `limits_updated` for everything else; the model keeps the status, replaced by each load and each event. Every sentence and number is a pure function in a new `crates/app/src/limits_vm.rs`, of the status, the limits and the time, tested without a window. The Settings section, the status bar's left zone and `queued_reason` draw those functions' answers.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit`; chrono; the crates `smithagents-core` and `smithagents-client`.

**Spec:** `docs/superpowers/specs/2026-11-28-resource-and-usage-limits-design.md`, section "The app". It builds on `docs/superpowers/plans/2026-11-28-resource-limits-daemon.md`, whose ten tasks are done first on the same branch.

## Global Constraints

**Words and the repository**
- The product is SmithAgents; the grouping is a **Workspace**, never a "Space". The part is called **limits** in every text a person reads.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments, docs or commit messages. Paths in docs are `/path/to/...`.
- `unsafe` stays forbidden. Plain English in comments and docs, in the voice of the code around them.

**Hard rules**
- Work only in `.worktrees/resource-limits` on `feat/resource-limits`. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or bare `git stash`. Never install anything; no new crate dependency. Never stop or signal a process you did not start.

**Tests**
- The GPUI tests never open a real window: they use `#[gpui_kit::test]`, `open_shell_options` and the fake commands of `crates/app/tests/common`, as `crates/app/tests/agent_defaults.rs` and `status_bar.rs` do. Texts are tested as pure functions in `crates/app/tests/limits_vm.rs`. A test's time is fixed (`ShellOptions::clock`, `common::intents::fixed_clock`), never the real clock.
- Link tests run the real daemon with `fake-claude`, as `crates/app/tests/link.rs` does; they never decide anything on the machine's numbers.
- No test runs a real `claude`, `gh` or `agent-browser`, uses the network beyond loopback, captures the screen or launches the desktop app.
- The full check, from the worktree's root, last before each commit, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Judge it by `cargo test exit 0` and the clippy, fmt and themegen exits, never by pass counts; wait for any other run first (`pgrep -fl 'cargo test --workspace'`). Known flakes, not yours to fix: the `smithagents-plugin-protocol` lib tests aborting inside `stabby`, wall-clock tests in `crates/server/tests/claude_harness.rs` under load, `a_command_sees_no_smithagents_variable`. If only a flake fails, run the whole check again and record both verdicts; three unclean runs in a row: stop and report BLOCKED.
- One commit per task, in the style of `git log` (`feat(app): …`, `docs: …`), with a body saying what changed and why, ending with the co-author trailer your session gives.

**What the daemon gives (from the daemon's plan)**
- `smithagents_core::limits`: `Limits`, `LimitsStatus { at, machine, usage, plan, holds }`, `MachineStatus { cpu_percent, memory, disks }`, `DiskStatus { repo_id, available_bytes, total_bytes }`, `UsageStatus { day, week }`, `PeriodUsage { from, to, counted_tokens, .., cost_usd, runs }`, `PlanWindow { window, status, utilization, resets_at, seen_at }`, `PlanStatus`, `Hold` (`Plan`, `TokensWeek`, `TokensDay`, `Disk`, `Memory`, `Cpu`, `Spacing`) with `Hold::on_every_intent`, and `GIB`. `EventKind::LimitsUpdated(LimitsStatus)`. `Client::limits()`.
- The status lists holds in this order: `plan`, `tokens_week`, `tokens_day`, the home's `disk`, `memory`, `cpu`, `spacing`, then repositories' `disk` holds. The `plan` list holds only readings to show, by window name. Every disk is listed (the home first), its numbers `null` when not available.
- A `PUT /v1/settings/agent-defaults` replaces the whole record: the app always sends the record it has with one value changed.

**Texts, exactly as the design gives them**
- Settings → Limits, a section of its own, the last, below "Source repositories" (a call made during Task 3; the design's call 20): caption `Hold the queue while`; controls `CPU use is above` (entries `50%` `60%` `70%` `80%` `90%` `95%`), `Free memory is below` (`1 GB` `2 GB` `4 GB` `8 GB` `16 GB` `32 GB`), `Free disk space is below` (`1 GB` `2 GB` `5 GB` `10 GB` `20 GB` `50 GB` `100 GB`), `Tokens used today reach` and `Tokens used this week reach` (`1M` `2M` `5M` `10M` `20M` `50M` `100M` `200M` `500M` `1B` `2B` `5B`), `The plan's limit is reached` (`Off`, `On`). Every menu has `Off` first. A stored value that is not offered shows as it is, no entry checked.
- Help line: `Limits hold queued intents only. A turn that is running is never stopped, and agents you start yourself never wait. CPU use is averaged over the last minute. With a machine limit or the plan limit on, queued intents start at least a minute apart.`
- Help line of the budgets: `Counts input, output and cache-write tokens of every turn and polish run. Cache reads are not counted. A day starts at midnight and a week on Monday, by the clock of the machine the daemon runs on.`
- The block captioned `Now`: `CPU 42% over the last minute`; `Memory 6.1 GB free of 16 GB`; `Disk 120 GB free` (the least free of the home and the repositories); `Today: 3.2M tokens, est. $41.20, 57 runs`, with a budget `Today: 3.2M of 5M tokens, est. $41.20, 57 runs`; `This week: 18.9M tokens, est. $212.00, 301 runs`; per window `5-hour window: 82% used, resets at 12:40 PM, read 12m ago`, a `rejected` one `5-hour window: limit reached, resets at 12:40 PM, read 12m ago`; with no reading `Plan usage: not known yet. The agent reports it with each turn.`; a reading not available `CPU use cannot be read on this machine, so its limit is not applied.` (and the same with `Memory` and `Disk space`).
- Window names: `five_hour` "5-hour window", `seven_day` "7-day window", `seven_day_opus` "7-day Opus window", `seven_day_sonnet` "7-day Sonnet window", `overage` "Extra usage", `unknown` "Plan"; any other as written with spaces for `_`.
- Status bar left zone, while connected: `CPU 42% · Memory 6.1 GB free · Disk 120 GB free`, a number not available left out. While an intent is Queued and a hold on every intent other than `spacing` exists, the first such hold instead, in the `status-warn` colour: `Queue held: the plan's limit is reached until 12:40 PM`, `Queue held: this week's token budget is used`, `Queue held: today's token budget is used`, `Queue held: 8.2 GB of disk space is free`, `Queue held: 3.1 GB of memory is free`, `Queue held: CPU use is at 91%`.
- A queued intent's reason, after its dependencies and its folder and before the slot:

  | Hold | Sentence |
  |---|---|
  | `plan` | `Waiting: the plan's usage limit is reached. It resets at 12:40 PM.` |
  | `plan`, no reset time | `Waiting: the plan's usage limit is reached. The queue tries again at 12:40 PM.` |
  | `tokens_week` | `Waiting: this week's token budget (50M) is used. A new week starts on Nov 30 at 12:00 AM.` |
  | `tokens_day` | `Waiting: today's token budget (5M) is used. A new day starts at 12:00 AM.` |
  | `disk`, the home | `Waiting: 8.2 GB of disk space is free where SmithAgents keeps its data. The limit is 10 GB.` |
  | `disk`, a repository | `Waiting: 8.2 GB of disk space is free where this repository is. The limit is 10 GB.` |
  | `memory` | `Waiting: 3.1 GB of memory is free. The limit is 4 GB.` |
  | `cpu` | `Waiting: CPU use is at 91%. The limit is 85%.` |
  | `spacing` | `Waiting: measuring the machine before the next agent starts.` |

- Times are in the app's own time zone, each moment with the offset the zone has at that moment (a `LocalZone`: `chrono::Local` in the app, a zone the test makes in a test, never the machine's). "est." because the cost is the agent CLI's own figure at list prices.

## Review Focus

1. **Changing one limit keeps every other value.** The queue limit and the five other limits the model has go out unchanged with the one that changed; a second choice while one is in flight sends nothing (Task 3, `choosing_a_limit_sends_the_whole_record_with_one_value_changed`).
2. **What is not known reads as not known.** A `null` CPU, memory or disk, an empty plan list, a period with no cost, a window with no utilization or no reset: never "0%", "0 GB" or "$0.00" (Task 2, `what_is_not_known_is_said_or_left_out`). A reading that has crossed its limit never reads as the limit, nor one under it as crossed (Task 2, `a_crossed_limit_never_reads_as_met`).
3. **Times near midnight and on other days.** A day's end reads "at 12:00 AM", a week's end two days away "on Nov 30 at 12:00 AM", a moment on a past day with its date, in the app's own zone east and west of UTC (Task 2, `times_read_in_the_apps_zone_today_or_on_another_day`), and with its own offset across a clock change (Task 2, `a_time_across_a_clock_change_reads_its_own_hour`).
4. **The right reason on the right intent.** A disk hold of another repository is never this intent's reason; dependencies and the folder come first; `spacing` comes after every other hold (Task 5, `a_queued_intent_names_the_first_hold_that_applies_to_it`).
5. **The left zone never disturbs the bar.** A long left text is cut and never moves the centered message; `spacing` alone, a repository's disk hold alone, or no queued intent never shows "Queue held" (Task 4).

## Decisions made while planning

1. **The status reaches the model as `Action::LimitsLoaded` at connect** (after the feedback settings, before `Connected`) and every 15 seconds while connected, for the machine's numbers, which no event carries when they only move; and as `limits_updated` events for everything else. The model keeps the last status across a reconnect; the Settings block and the status bar draw it only while connected, and a queued intent's reason uses the last one known.
2. **Numbers.** GB of 2^30 bytes with one decimal under 10 GB (a trailing `.0` dropped) and whole GB from 10 up, which gives every example (`6.1 GB`, `16 GB`, `120 GB`, `8.2 GB`, `3.1 GB`). Tokens with one decimal of `K`, `M` or `B` (`.0` dropped; a value that rounds to 1000 of a unit takes the next), below 1000 as they are. CPU and utilization rounded to whole percent. Cost with two decimals. `1 run`, `2 runs`. A reading is never shown on the other side of its limit: free memory and disk space are rounded down (a byte count half a byte short of a tenth counts as it, so the examples keep their text), tokens used are rounded down, and CPU use is moved to the side of its limit it is on (`86%` for 85.3 over 85; `91%` for 91.3), in the hold sentences, the status bar and the `Now` block alike.
3. **Times.** A moment that is not before now and whose local date is today, or that is exactly the midnight that ends today, reads `12:40 PM` (so a day budget's end is "at 12:00 AM", as the design's sentence has it); any other moment, on another day or already passed (earlier today too), reads with its date, `Nov 30 at 12:00 AM`, `Nov 27 at 12:40 PM` or `Nov 28 at 9:00 AM`. Each moment is read with the offset the zone has at that moment, so a week that ends after a clock change reads its own hour. "at" and "on" go before them (`resets at 12:40 PM`, `starts on Nov 30 at 12:00 AM`); "until" takes the bare form (`until Nov 30 at 12:00 AM`).
4. **A part that is not known is left out of its line**: no "est." without a cost, no "% used" without a utilization, no "resets" without a reset time. A reading less than a minute old reads `read just now`.
5. **The plan's switch is a menu of `Off` and `On`**, drawn and sent through the same control as the five numbers.
6. **One change in flight for the whole section**, the queue limit included; while it runs every control of the section is disabled and the one sent shows loading. A refusal shows under the control that sent it.
7. **The `Now` block is not drawn while not connected or before the first status**; `Disk` is the least free of the disks with a reading, and says it cannot be read only when none has one.
8. **`queued_reason` takes the time and the zone** (`queued_reason(model, intent, now, zone)`), as `intent_cards` takes the time.
9. **The app's zone.** The texts take the instant now and a `LocalZone` (Task 2). `ShellState::zone()`, added by the first task that draws a time (Task 3), gives `chrono::Local`, or, with an injected clock (`ShellOptions::clock`), that clock's offset as a zone of one offset, so no test reads the machine's zone.

---

### Task 1: The link and the model

**Files:**
- Modify: `crates/app/src/model.rs`, `crates/app/src/link.rs`
- Test: `crates/app/tests/model.rs`, `crates/app/tests/link.rs`, `crates/app/tests/intent_link.rs` (its connect sequence)

**Interfaces:**
- Consumes: `Client::limits`, `EventKind::LimitsUpdated`, `LimitsStatus`.
- Produces:
  ```rust
  // model
  Action::LimitsLoaded(LimitsStatus)     // the status, as loaded at connect and every 15 s
  impl ShellModel {
      /// The daemon's limits status, once loaded; kept across a reconnect.
      pub fn limits(&self) -> Option<&LimitsStatus>;
  }
  ```
- `LimitsLoaded` and a `LimitsUpdated` event replace the status; either counts as a change (`revision`) only when the status differs. `link::connect_and_forward` fetches `client.limits()` after the feedback settings and sends `LimitsLoaded` after `FeedbackSettingsLoaded`, before `Connected`, and again every 15 seconds while connected; `DaemonLink::start`'s doc lists it.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/model.rs
  #[test]
  fn the_limits_status_is_loaded_then_replaced_by_its_event() {
      let mut m = ShellModel::new();
      m.apply(snapshot(vec![], 5));
      assert_eq!(m.limits(), None);
      let first = status(Some(42.0));               // a status with that CPU mean
      let r0 = m.revision();
      m.apply(Action::LimitsLoaded(first.clone()));
      assert_eq!((m.limits(), m.revision()), (Some(&first), r0 + 1));
      m.apply(ev(6, EventKind::LimitsUpdated(first.clone())));
      assert_eq!(m.revision(), r0 + 1, "an equal status changes nothing");
      let second = status(Some(43.0));
      m.apply(ev(7, EventKind::LimitsUpdated(second.clone())));
      assert_eq!(m.limits(), Some(&second));
      m.apply(Action::ConnectionChanged(Connection::Reconnecting));
      assert_eq!(m.limits(), Some(&second), "kept across a reconnect");
  }

  // crates/app/tests/link.rs: loads_then_connected also takes Action::LimitsLoaded after the
  // feedback settings and returns it; snapshot_then_connected asserts of it only what does not
  // depend on the machine:
  assert!(limits.holds.is_empty() && limits.plan.is_empty());
  assert_eq!(limits.usage.day.runs, 0);

  #[tokio::test]
  async fn changing_a_limit_brings_a_limits_event() {
      // connected; link.set_agent_defaults(AgentDefaults { limits: Limits { tokens_per_day:
      // Some(5_000_000), ..Default::default() }, ..Default::default() }); then until an
      // Action::Event whose kind is LimitsUpdated arrives
  }
  ```

  `crates/app/tests/intent_link.rs` expects `Action::LimitsLoaded(_)` between the feedback settings and `Connected`.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test model limits 2>&1 | tail -20`. Expected: `no variant named LimitsLoaded`.

- [ ] **Step 3: The model and the link** as under Interfaces. The model's `apply_event` arm for `LimitsUpdated` leaves the arm that returns `false`.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): the link loads the limits status and the model follows its events`.

---

### Task 2: The texts

Every number and sentence of the part, as pure functions.

**Files:**
- Create: `crates/app/src/limits_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod limits_vm;`)
- Test: `crates/app/tests/limits_vm.rs`

**Interfaces:**
- Consumes: Task 1's `ShellModel::limits`; the core types.
- Produces (`smithagents_app::limits_vm`):
  ```rust
  pub const LIMITS_CAPTION: &str;          // "Hold the queue while"
  pub const LIMITS_HELP: &str;             // the help line, exactly
  pub const BUDGETS_HELP: &str;            // the help line of the budgets, exactly
  pub const NOW_CAPTION: &str;             // "Now"
  pub const PLAN_NOT_KNOWN: &str;          // "Plan usage: not known yet. The agent reports it with each turn."

  pub const CPU_CHOICES: [u64; 6];         // 50, 60, 70, 80, 90, 95
  pub const MEMORY_CHOICES: [u64; 6];      // 1, 2, 4, 8, 16, 32
  pub const DISK_CHOICES: [u64; 7];        // 1, 2, 5, 10, 20, 50, 100
  pub const TOKEN_CHOICES: [u64; 12];      // 1M .. 5B as in Global Constraints

  /// One of the six limits Settings offers.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum LimitField { Cpu, Memory, Disk, TokensDay, TokensWeek, Plan }
  impl LimitField {
      pub const ALL: [LimitField; 6];      // in that order
      pub fn label(self) -> &'static str;  // "CPU use is above", …, "The plan's limit is reached"
      /// Element id stem: "limit-cpu", "limit-memory", "limit-disk",
      /// "limit-tokens-day", "limit-tokens-week", "limit-plan".
      pub fn id(self) -> &'static str;
      /// The values offered after "Off"; the plan's is `[1]`, meaning On.
      pub fn offered(self) -> &'static [u64];
      /// The value `limits` holds (`None`: off; the plan: `Some(1)` when on).
      pub fn value(self, limits: &Limits) -> Option<u64>;
      /// `limits` with this field set to `value`, every other field as it was.
      pub fn with(self, limits: &Limits, value: Option<u64>) -> Limits;
      /// "Off", "85%", "4 GB", "5M", "On".
      pub fn value_label(self, value: Option<u64>) -> String;
  }

  pub fn gb_text(bytes: u64) -> String;                   // "6.1 GB", "16 GB", "120 GB"
  pub fn free_gb_text(bytes: u64) -> String;              // rounded down: "3.9 GB" for 3.97 GB
  pub fn tokens_text(tokens: u64) -> String;              // "950", "22.7K", "3.2M", "5B"
  pub fn used_tokens_text(tokens: u64) -> String;         // rounded down: "4.9M" for 4,960,000
  pub fn cost_text(usd: f64) -> String;                   // "$41.20"
  pub fn percent_text(percent: f64) -> String;            // "91%"
  /// CPU use on the side of its limit it is on: "86%" for 85.3 over 85.
  pub fn cpu_text(percent: f64, max_percent: Option<u8>) -> String;
  /// The local time of an instant, with the offset the zone has at that instant.
  pub trait LocalZone { fn local(&self, at: DateTime<Utc>) -> DateTime<FixedOffset>; }
  impl LocalZone for chrono::Local;                       // the app's
  impl LocalZone for FixedOffset;                         // one offset all year
  /// "12:40 PM" on `now`'s day in `zone` or at the midnight that ends it, else "Nov 30 at 12:00 AM".
  pub fn moment_text(at: DateTime<Utc>, now: DateTime<Utc>, zone: &dyn LocalZone) -> String;
  /// "at 12:40 PM", or "on Nov 30 at 12:00 AM".
  pub fn at_text(at: DateTime<Utc>, now: DateTime<Utc>, zone: &dyn LocalZone) -> String;
  pub fn window_name(window: &str) -> String;

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct NowLine { pub id: String, pub text: String }
  /// The `Now` block, in order: CPU, memory, disk, today, this week, then one line per
  /// plan window (or PLAN_NOT_KNOWN). Ids: "limits-now-cpu", "-memory", "-disk", "-day",
  /// "-week", "limits-now-plan-<window>" (or "limits-now-plan").
  pub fn now_lines(status: &LimitsStatus, limits: &Limits, now: DateTime<Utc>, zone: &dyn LocalZone) -> Vec<NowLine>;

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct LimitsZoneVm { pub text: String, /** a hold, drawn in status-warn */ pub held: bool }
  /// The status bar's left zone: `None` unless connected with a status, or when it has nothing to say.
  pub fn limits_zone(model: &ShellModel, now: DateTime<Utc>, zone: &dyn LocalZone) -> Option<LimitsZoneVm>;

  /// The first hold of `status` that applies to an intent of `repo`, with `spacing`
  /// after every other: one on every intent, or a `disk` hold of `repo`.
  pub fn hold_for(status: &LimitsStatus, repo: RepoId) -> Option<&Hold>;
  /// A queued intent's sentence for `hold` (the table in Global Constraints).
  pub fn hold_reason(hold: &Hold, now: DateTime<Utc>, zone: &dyn LocalZone) -> String;
  ```

- [ ] **Step 1: Write the failing tests** (`NOW` is `2026-11-28T10:04:05-05:00`, the design's Saturday, as an instant, and `ZONE` its offset; `example()` is the design's status example as a `LimitsStatus`)

  ```rust
  #[test]
  fn numbers_read_as_the_design_shows_them() {
      for (bytes, text) in [(6_549_825_126, "6.1 GB"), (17_179_869_184, "16 GB"),
                            (128_849_018_880, "120 GB"), (8_804_682_957, "8.2 GB"),
                            (3_328_599_654, "3.1 GB"), (0, "0 GB"), (10_694_000_000, "10 GB")] {
          assert_eq!(gb_text(bytes), text, "{bytes}");
      }
      for (n, text) in [(3_200_000, "3.2M"), (18_900_000, "18.9M"), (5_000_000_000, "5B"),
                        (50_000_000, "50M"), (22_693, "22.7K"), (999_950, "1M"), (950, "950"), (0, "0")] {
          assert_eq!(tokens_text(n), text, "{n}");
      }
      assert_eq!((cost_text(41.2), cost_text(212.0)), ("$41.20".into(), "$212.00".into()));
      assert_eq!((percent_text(91.3), percent_text(42.0)), ("91%".into(), "42%".into()));
  }

  #[test]
  fn times_read_in_the_apps_zone_today_or_on_another_day() {
      let (now, zone) = local("2026-11-28T10:04:05-05:00");   // the instant, and its offset as a zone
      assert_eq!(at_text(t("2026-11-28T17:40:00Z"), now, &zone), "at 12:40 PM");
      assert_eq!(at_text(t("2026-11-29T04:59:59Z"), now, &zone), "at 11:59 PM");
      assert_eq!(at_text(t("2026-11-29T05:00:00Z"), now, &zone), "at 12:00 AM");   // the midnight ending today
      assert_eq!(at_text(t("2026-11-29T05:00:01Z"), now, &zone), "on Nov 29 at 12:00 AM");
      assert_eq!(at_text(t("2026-11-30T05:00:00Z"), now, &zone), "on Nov 30 at 12:00 AM");
      assert_eq!(at_text(t("2026-11-27T17:40:00Z"), now, &zone), "on Nov 27 at 12:40 PM");   // a past day
      assert_eq!(moment_text(t("2026-11-30T05:00:00Z"), now, &zone), "Nov 30 at 12:00 AM");
      // east of UTC: now 2026-11-28T23:30:00+09:00, the reset at 2026-11-28T15:00:00Z is "at 12:00 AM"
  }

  #[test]
  fn a_time_across_a_clock_change_reads_its_own_hour() {
      // a zone of the test's own, -04:00 then -05:00 from 2026-11-01T06:00:00Z: read on Saturday
      // Oct 31, a week ending 2026-11-02T05:00:00Z starts "on Nov 2 at 12:00 AM" (not 1:00 AM);
      // and -05:00 then -04:00 from 2026-03-08T07:00:00Z: one ending 2026-03-09T04:00:00Z starts
      // "on Mar 9 at 12:00 AM" (not Mar 8 at 11:00 PM)
  }

  #[test]
  fn a_crossed_limit_never_reads_as_met() {
      // 3.97 GB free under 4: "3.9 GB"; 9.96 GB under 10: "9.9 GB"; CPU 85.3 over 85: "86%";
      // 4,960,000 tokens of a 5M budget: "4.9M of 5M"; exactly on each limit, the limit
  }

  #[test]
  fn the_now_block_of_the_designs_example() {
      let mut limits = Limits::default();
      limits.tokens_per_day = Some(5_000_000);
      let lines: Vec<String> = now_lines(&example(), &limits, NOW, &ZONE).into_iter().map(|l| l.text).collect();
      assert_eq!(lines, [
          "CPU 91% over the last minute",
          "Memory 6.1 GB free of 16 GB",
          "Disk 80 GB free",                               // the repository's 85_899_345_920, the least
          "Today: 3.2M of 5M tokens, est. $41.20, 57 runs",
          "This week: 18.9M tokens, est. $212.00, 301 runs",
          "5-hour window: 82% used, resets at 12:40 PM, read 12m ago",
      ]);
      // the same window rejected: "5-hour window: limit reached, resets at 12:40 PM, read 12m ago"
  }

  #[test]
  fn what_is_not_known_is_said_or_left_out() {
      // cpu_percent, memory and every disk null:
      //   "CPU use cannot be read on this machine, so its limit is not applied."
      //   "Memory cannot be read on this machine, so its limit is not applied."
      //   "Disk space cannot be read on this machine, so its limit is not applied."
      // one disk null and one with a reading: "Disk <that one> free"
      // plan []: PLAN_NOT_KNOWN; a period with cost null and 1 run: "Today: 3.2M tokens, 1 run"
      // a window with no utilization and no reset, seen 30 s ago: "7-day window: read just now"
  }

  #[test]
  fn window_names() {
      for (name, text) in [("five_hour", "5-hour window"), ("seven_day", "7-day window"),
                           ("seven_day_opus", "7-day Opus window"), ("seven_day_sonnet", "7-day Sonnet window"),
                           ("overage", "Extra usage"), ("unknown", "Plan"), ("team_monthly", "team monthly")] {
          assert_eq!(window_name(name), text);
      }
  }

  #[test]
  fn each_hold_has_its_sentence() {
      // the table of Global Constraints, row by row, with the design's numbers: plan reset
      // 2026-11-28T17:40:00Z; the same with resets_at None and until 17:40; tokens_week
      // budget 50_000_000 until 2026-11-30T05:00:00Z; tokens_day 5_000_000 until
      // 2026-11-29T05:00:00Z; disk 8_804_682_957 with min 10, home and a repository;
      // memory 3_328_599_654 min 4; cpu 91.3 max 85; spacing
  }

  #[test]
  fn the_left_zone_shows_numbers_or_the_first_hold_on_every_intent() {
      // connected, example(), a Queued intent: Some(LimitsZoneVm { text: "Queue held: CPU use is at 91%", held: true })
      // no Queued intent: "CPU 91% · Memory 6.1 GB free · Disk 80 GB free", held false
      // each design text for plan (until 17:40 -> "until 12:40 PM"), week, day, home disk, memory, cpu
      // holds [Spacing] or [Disk of a repository] with a Queued intent: the numbers line
      // memory null: "CPU 91% · Disk 80 GB free"; everything null: None
      // not connected, or no status: None
  }

  #[test]
  fn the_settings_controls_offer_the_designs_values() {
      assert_eq!(LimitField::ALL.map(LimitField::label), ["CPU use is above", "Free memory is below",
          "Free disk space is below", "Tokens used today reach", "Tokens used this week reach",
          "The plan's limit is reached"]);
      assert_eq!(LimitField::Cpu.offered().iter().map(|v| LimitField::Cpu.value_label(Some(*v))).collect::<Vec<_>>(),
                 ["50%", "60%", "70%", "80%", "90%", "95%"]);
      // Memory "1 GB" .. "32 GB"; Disk "1 GB" .. "100 GB"; tokens "1M" .. "5B"; Plan ["On"]
      assert_eq!(LimitField::Cpu.value_label(None), "Off");
      assert_eq!(LimitField::Cpu.value_label(Some(85)), "85%");      // stored, not offered
      let l = Limits { memory_min_free_gb: Some(8), hold_on_plan_limit: true, ..Default::default() };
      assert_eq!(LimitField::Cpu.with(&l, Some(80)), Limits { cpu_max_percent: Some(80), ..l.clone() });
      assert_eq!(LimitField::Plan.with(&l, None), Limits { hold_on_plan_limit: false, ..l.clone() });
      assert_eq!((LimitField::Plan.value(&l), LimitField::Disk.value(&l)), (Some(1), None));
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test limits_vm 2>&1 | tail -20`.

- [ ] **Step 3: Write `limits_vm.rs`** as under Interfaces and Decisions 2 to 4. Times are formatted with `%-I:%M %p` and `%b %-d`, as `created_text` formats them. A line is built from the parts that are known, joined by ", ".

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): the texts of the limits, as pure functions`.

---

### Task 3: The Settings controls and the `Now` block

**Files:**
- Create: `crates/app/src/views/settings/limits.rs` (the Limits section)
- Modify: `crates/app/src/views/settings/agent_defaults.rs` (what both sections send changes with), `crates/app/src/views/settings/mod.rs` (the pane's state, the module doc, the exports), `crates/app/src/view_models.rs` (`SettingsSection::Limits`, last)
- Test: `crates/app/tests/agent_defaults.rs`

**Interfaces:**
- Consumes: Task 2's `LimitField`, texts, `now_lines` and `LocalZone`; Task 1's `ShellModel::limits`; `ShellState::now`, and `ShellState::zone` (Decision 9), which this task adds.
- Produces (`smithagents_app::views::settings`):
  ```rust
  pub const LIMITS_CAPTION_ID: &str = "limits-caption";
  pub const LIMITS_HELP_ID: &str = "limits-help";
  pub const BUDGETS_HELP_ID: &str = "limits-budgets-help";
  pub const LIMITS_NOW_ID: &str = "limits-now";            // the block (a labeled group "Now")
  /// A limit's menu entry: "<field id>-off", "<field id>-<value>", the plan's "limit-plan-on".
  pub fn limit_item_id(field: LimitField, value: Option<u64>) -> ElementId;
  /// The line under a limit's control that says why its change failed: "<field id>-error".
  pub fn limit_error_id(field: LimitField) -> ElementId;
  ```
- Layout, in the Settings section "Limits", the last (below "Source repositories"; "Agent defaults" keeps only the queue limit): the caption, then one row per `LimitField::ALL` (its label as the control's caption, a dropdown button whose id is `field.id()` and whose label is `field.value_label(current)`), then the two help lines, then, while connected and the model has a status, the `Now` block: its caption and one `Label` per `now_lines` entry with that entry's id. Each menu is built like `queue_limit_menu`: `Off` first, then `offered()`, the current value checked, a stored value not offered checked nowhere.
- Behaviour: the pane keeps one change in flight for the record, across Agent defaults and Limits (`defaults_command`), and the refusal of the last change with the control it belongs to (`defaults_error: Option<(DefaultsControl, String)>`, `DefaultsControl` being the queue limit or a `LimitField`). Choosing sends `AgentDefaults { queue_limit, limits: field.with(&limits, choice) }` from the model's defaults; nothing changes on screen until the daemon's answer reaches the model; while it runs every control of both sections is disabled and the one sent shows loading; a choice made then sends nothing. A refusal, or no answer within the command timeout, shows (`intent_error_text`, or the timeout's sentence) under the control that sent it, as a `Status` node. The connection dropping gives the change up, as it does today.

- [ ] **Step 1: Write the failing tests** (the `open` helper takes the defaults to load as an `Option<AgentDefaults>`, and a status to load; the shell's clock is fixed at `NOW`)

  ```rust
  #[gpui_kit::test]
  fn the_limits_are_off_with_the_designs_captions_and_help(cx: &mut TestAppContext) {
      // defaults loaded with every limit off
      // label_of(LIMITS_CAPTION_ID) == "Hold the queue while"; each field's button says "Off";
      // LIMITS_HELP_ID and BUDGETS_HELP_ID read the two help lines exactly
      // the CPU menu: limit-cpu-off (checked), limit-cpu-50 .. limit-cpu-95 (none checked)
  }

  #[gpui_kit::test]
  fn a_stored_value_not_offered_shows_as_it_is(cx: &mut TestAppContext) {
      // cpu_max_percent Some(85): the button says "85%"; no entry of its menu is checked
  }

  #[gpui_kit::test]
  fn choosing_a_limit_sends_the_whole_record_with_one_value_changed(cx: &mut TestAppContext) {
      // defaults: queue_limit Some(3), limits { memory_min_free_gb: Some(8), tokens_per_week: Some(50_000_000) }
      choose_limit(cx, &opened, LimitField::Cpu, Some(80));
      assert_eq!(calls(&opened), [IntentCall::SetDefaults(AgentDefaults { queue_limit: Some(3),
          limits: Limits { cpu_max_percent: Some(80), memory_min_free_gb: Some(8),
                           tokens_per_week: Some(50_000_000), ..Default::default() } })]);
      // the CPU button still says "Off"; every control of the section (queue limit included) is disabled
      choose_limit(cx, &opened, LimitField::Disk, Some(10));          // while in flight
      assert_eq!(calls(&opened).len(), 1);
      // the answer reaches the model (AgentDefaultsLoaded): "80%", controls enabled again
      // then Plan On sends hold_on_plan_limit true; then Memory Off sends memory_min_free_gb None
  }

  #[gpui_kit::test]
  fn a_refused_limit_says_why_under_its_own_control(cx: &mut TestAppContext) {
      // queue Err(api_error(400, "invalid", "cpu_max_percent must be 10 to 99 (0 or null turns it off)"))
      // choose CPU 50: label_of(limit_error_id(Cpu)) == "Cpu_max_percent must be 10 to 99 (0 or null turns it off)",
      // role Status; no line under the queue limit; the button still "Off" and enabled
  }

  #[gpui_kit::test]
  fn the_now_block_draws_the_status_while_connected(cx: &mut TestAppContext) {
      // the status example loaded, the clock at NOW: each now_lines entry is a node with its id and text
      // dispatch ConnectionChanged(Reconnecting): LIMITS_NOW_ID is gone, the controls stay
  }
  ```

  The existing tests of the file keep passing: their `open` calls pass `AgentDefaults { queue_limit, ..Default::default() }` and no status.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test agent_defaults limits 2>&1 | tail -20`.

- [ ] **Step 3: The section** as under Interfaces. `set_queue_limit` becomes one `set_defaults(control, defaults, window, cx)` that every control calls. The module doc of `views/settings/mod.rs` describes the section's new controls.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): Settings sets the limits and shows what the daemon measures`.

---

### Task 4: The status bar

**Files:**
- Modify: `crates/app/src/views/status_bar.rs`, `crates/app/src/shell.rs` (passes the zone), `crates/app/src/shell_state.rs` (`limits_zone`)
- Test: `crates/app/tests/status_bar.rs`

**Interfaces:**
- Consumes: Task 2's `limits_zone`.
- Produces:
  ```rust
  // views::status_bar
  pub const STATUS_LIMITS_ID: &str = "status-limits";
  pub fn status_bar(message: Option<StatusMessage>, limits: Option<LimitsZoneVm>,
                    native: Option<&NativeTheme>, cx: &App) -> impl IntoElement;
  // shell_state
  impl ShellState { pub fn limits_zone(&self) -> Option<LimitsZoneVm>; }  // limits_zone(model, now, zone) with self.now() and self.zone()
  ```
- The left zone keeps its `flex_1` with a zero basis, so it and the right zone still share the spare room; inside it a `Status` node `STATUS_LIMITS_ID`, named by its text, truncated with an ellipsis, in the bar's foreground, or `status-warn` when `held`. The module doc says what the left zone shows.

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[gpui_kit::test]
  fn the_left_zone_shows_the_machine_while_connected(cx: &mut TestAppContext) {
      // connected with the status example loaded, no intent: the node STATUS_LIMITS_ID has role
      // Status and label "CPU 91% · Memory 6.1 GB free · Disk 80 GB free", and lies left of the center
      // ConnectionChanged(Reconnecting): no such node
  }

  #[gpui_kit::test]
  fn a_queued_intent_under_a_hold_shows_the_hold(cx: &mut TestAppContext) {
      // the status example (a cpu hold) and a Queued intent: label "Queue held: CPU use is at 91%"
      // holds [Spacing] only: the numbers line again
  }

  #[gpui_kit::test]
  fn the_left_text_never_moves_the_centered_message(cx: &mut TestAppContext) {
      // at MIN_WINDOW_SIZE, a Queued intent under a plan hold until another day (the longest
      // left text: "Queue held: the plan's limit is reached until Nov 30 at 12:00 AM") and the
      // transient message "Centered": the message's middle is within 8 px of the window's middle
      // (as a_short_message_is_centered_in_the_window measures it), the zone's right edge is at
      // or left of the message's left edge, and the zone is no taller than the bar
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test status_bar left_zone 2>&1 | tail -20`.

- [ ] **Step 3: The zone** as under Interfaces; `shell.rs` passes `state.limits_zone()`.

- [ ] **Step 4: Run the full check.** Expected: clean; every status bar test of before unchanged.

- [ ] **Step 5: Commit** — `feat(app): the status bar's left zone shows the machine, or the hold on the queue`.

---

### Task 5: The queued reason, and the guide

**Files:**
- Modify: `crates/app/src/intent_vm.rs` (`queued_reason`), `crates/app/src/views/intents/actions.rs` (passes the time)
- Create: `docs/limits.md`
- Test: `crates/app/tests/intent_vm.rs`

**Interfaces:**
- Consumes: Task 2's `hold_for` and `hold_reason`; Task 1's `ShellModel::limits`.
- Produces:
  ```rust
  /// Why a queued intent has not started yet: its dependencies not resolved; else, on a
  /// plain folder, what holds the folder; else the first hold of the model's limits status
  /// that applies to it (`hold_for`); else that it waits for a free agent slot.
  pub fn queued_reason(model: &ShellModel, intent: &Intent, now: DateTime<Utc>, zone: &dyn LocalZone) -> String;
  ```
- Every existing call passes a time and a zone: the tests a fixed time and a zone of one offset, `actions.rs` the state's `now()` and `zone()`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[test]
  fn a_queued_intent_names_the_first_hold_that_applies_to_it() {
      let (now, zone) = local("2026-11-28T10:04:05-05:00");
      // a model with the status: holds [Disk of another repository, Memory 3_328_599_654 min 4, Spacing]
      assert_eq!(queued_reason(&model, &me, now, &zone), "Waiting: 3.1 GB of memory is free. The limit is 4 GB.");
      // holds [Disk of another repository]: "Waiting for a free agent slot."
      // holds [Disk of me's repository 8_804_682_957 min 10]:
      //   "Waiting: 8.2 GB of disk space is free where this repository is. The limit is 10 GB."
      // holds [Spacing]: "Waiting: measuring the machine before the next agent starts."
      // a dependency not resolved, under the same holds: "Waiting for a-one to be resolved."
      // me on a plain folder another intent holds, under the same holds: HOLDER_TEXT
      // no status loaded: the slot sentence
  }
  ```

  The existing `queued_reasons` and `a_queued_intent_on_a_plain_folder_says_what_holds_the_folder` pass a fixed time and keep their sentences.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test intent_vm queued 2>&1 | tail -20`.

- [ ] **Step 3: `queued_reason`** as under Interfaces.

- [ ] **Step 4: Write `docs/limits.md`**, in the voice of `docs/feedback.md`, from the design (its "The design" and "The app"): what a limit and a hold are and that everything is off until set; where they are set, Settings → Limits; each control, its values and what holds while it is crossed; how CPU, memory and disk are measured and why macOS shows less free memory than you expect and Finder more disk than `df`; what a budget counts and when a day and a week start; what the plan's windows say, that they are known only as of the last turn, how the plan hold ends and how to get out of a wrong one (message an agent, or turn the setting off); spacing; what is never held; what the status bar and a queued intent say; the API (`PUT /v1/settings/agent-defaults` with its `limits` object and ranges, `GET /v1/limits`, the `limits_updated` event); and what is not built (the design's non-goals: no stopping a running turn, no ceiling on the plan's windows, no budget in dollars, no history or usage per agent on screen, no time-zone setting, no notifications, no container or Windows measurements). Paths are written `/path/to/...`.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): a queued intent says which limit holds it, and the guide to limits`.

---

## After the last task

- The owner can set every limit in Settings, sees the daemon's numbers and the plan's windows, and reads on a queued intent and in the status bar which limit holds the queue.
- The whole-branch review reads the diff of both plans against the design's "Worth a test" list and both Review Focus lists.
- Nothing is pushed and no pull request is opened.
