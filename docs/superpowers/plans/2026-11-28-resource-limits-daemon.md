# Resource and Usage Limits: the Daemon — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The daemon measures its machine, records what every turn and polish run used, keeps the plan's windows as last reported, and holds queued intents while a limit the owner set is crossed; `GET /v1/limits` and the `limits_updated` event say what it knows.

**Architecture:** A limits monitor (`crates/server/src/limits/`) samples the machine through a probe, reads usage rows and plan readings from the store, and tells time through a wall-clock seam. Pure rules turn those into holds; the gate is the holds split into "every intent" and "these repositories". Both places that decide a start ask one helper, `IntentService::startable`, which adds the gate to the folder rule folder mode built. The agent service holds the monitor (a setter, as `set_scheduler` is), records usage and plan readings from two new harness events, and the intent service records polish usage through it.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite, serde, chrono (`Local` for the daemon's clock), thiserror; `sysinfo` (new) and `fs2` (already a dependency) for the machine.

**Spec:** `docs/superpowers/specs/2026-11-28-resource-and-usage-limits-design.md`. Read it before any task. This is the first of two plans on the branch `feat/resource-limits`; the second, `docs/superpowers/plans/2026-11-28-resource-limits-app.md`, builds the app on what this one makes.

## Global Constraints

**Words and the repository**
- The product is SmithAgents; the older name is never used. The grouping is a **Workspace**, never a "Space". The part is called **limits** in every text a person reads (chain D owns "monitors"); `LimitsMonitor` is the type's name only.
- A **limit** is a number the owner sets; a **hold** is a limit crossed now. A **run** is one call of the agent CLI that reports usage (a turn, or a polish pass). **Counted tokens** are input + output + cache-write tokens; cache reads are recorded and shown but never counted.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments, docs or commit messages. Paths in docs are `/path/to/...`.
- `unsafe` stays forbidden. Plain English in comments and messages, in the voice of the code around them.

**Hard rules**
- Work only in `.worktrees/resource-limits` on `feat/resource-limits`. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or bare `git stash`. Never install anything. Never stop or signal a process you did not start.
- One new crate dependency: `sysinfo` in `crates/server` only, as `default-features = false, features = ["system"]`. Its version is `0.31.4`, the one already in `Cargo.lock` (through GPUI), so the lock gains no second copy and nothing is downloaded; read that version's documentation in the Cargo registry folder before using it (the names below are those of 0.31). `fs2` is already a dependency of the daemon.
- Migration `0007_limits.sql`. D1 takes `0006` on another branch; if the order of merges changes, the coordinator renames the file.
- `smithagents_core::PROTOCOL` becomes `3`: the number on `main` (`2`) plus one, which the coordinator sets again after the rebase.

**Tests**
- No test runs a real `claude`, `gh`, `git` host, `mise` or `agent-browser`, uses the network beyond loopback, captures the screen or launches the desktop app. `claude` is `crates/server/tests/bin/fake-claude`; new stream lines are written by hand in the form of `crates/server/tests/fixtures/`.
- No test's result depends on the machine it runs on or on the real clock. The machine is a `ScriptedProbe`, time is a `FixedClock`, and a sample is taken with `LimitsMonitor::sample_now`. The one exception is `SysinfoProbe`'s own test, which checks only that its answers are possible. Daemon-process tests (which run the real probe) never decide anything on the machine's numbers.
- The full check, from the worktree's root, last before each commit, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Judge it by `cargo test exit 0` and the clippy, fmt and themegen exits, never by pass counts. Before starting it, wait for any other run (`pgrep -fl 'cargo test --workspace'`). Known flakes, not yours to fix: the `smithagents-plugin-protocol` lib tests aborting inside `stabby` (exit 101 with "0 failed"), wall-clock tests in `crates/server/tests/claude_harness.rs` under load, `a_command_sees_no_smithagents_variable`. If only a flake fails, run the whole check again and record both verdicts; three unclean runs in a row: stop and report BLOCKED.
- One commit per task, in the style of `git log`, with a body saying what changed and why, ending with the co-author trailer your session gives.

**The limits (exact)**
- `AgentDefaults { queue_limit, limits: Limits }`; `Limits { cpu_max_percent: Option<u8>, memory_min_free_gb: Option<u32>, disk_min_free_gb: Option<u32>, tokens_per_day: Option<u64>, tokens_per_week: Option<u64>, hold_on_plan_limit: bool }`. Every limit is off by default (`null`, `false`). A stored record without `limits`, or a `PUT` body without it, reads as every limit off.
- Accepted: `cpu_max_percent` 10 to 99; `memory_min_free_gb` 1 to 1024; `disk_min_free_gb` 1 to 100000; `tokens_per_day` and `tokens_per_week` 1000 to 1000000000000. A `0` is stored as `null`. Outside its range: 400 `invalid`, message exactly `<field> must be <min> to <max> (0 or null turns it off)`, and nothing is stored. A limit is never checked against the machine's size.
- 1 GB is 2^30 bytes (`smithagents_core::limits::GIB`).

**Measuring and holding (exact)**
- CPU and memory are sampled every 5 seconds; the disks (the daemon's home, and the folder of every repository) on the first sample and every 30 seconds. A disk read is given up on after 2 seconds. Missed samples are skipped, never made up.
- CPU is judged on the mean of the samples of the last 60 seconds and holds while the mean is above the limit; memory and disk on the latest reading, holding while it is below the floor. Disk space below the floor at the home holds every intent; at a repository's folder, that repository's intents.
- A reading that cannot be taken is "not available": its limit holds nothing, and it is logged once when it starts and once when it ends.
- Budgets: a day runs from local midnight to midnight, a week from Monday at local midnight, by the clock and time zone of the daemon's machine; where midnight does not exist, the first moment that does. A run counts in the period in which it reported. A budget holds while the period's counted tokens have reached it, until the period ends. Sums are taken from the rows at each check.
- Plan: the newest reading of all decides. With `hold_on_plan_limit` on, a `rejected` newest reading holds until its reset time; a reset time that is missing, not after the reading, or more than 8 days after it is not believed, and the hold then ends 30 minutes after the reading, with `resets_at: null`. A newer reading that is not `rejected` ends the hold at once. `allowed_warning` holds nothing. A reading is shown until its reset time passes, or for 8 days when it has none.
- Spacing: while a CPU, memory or disk limit or the plan hold is on, at most one intent starts every 60 seconds; with a CPU limit on, nothing starts in the monitor's first 60 seconds either. A token budget alone spaces nothing.
- Holds are listed in this order: `plan`, `tokens_week`, `tokens_day`, `disk` of the home, `memory`, `cpu`, `spacing`, then the `disk` holds of repositories.
- **How limits and folders combine.** An intent starts only when its accepted dependencies are resolved, its plain folder is not held, no hold is on every intent, its repository's disk is not under the floor, and a slot is free; an intent held by its folder or its repository's disk takes no slot. A queued intent's reason is shown in this order (the app does it, in the next plan): dependencies, then the folder, then the first hold that applies to it, then the slot.
- Never held: a chat message, an agent the owner starts, a polish pass, a turn in flight. Nothing stops, pauses or slows a running turn.
- Waking: after a pass the scheduler tells the monitor how many intents would have started with no limit; while that number is above zero the monitor kicks the scheduler after every sample. The same number counts as running for the idle monitor.
- Publishing: the monitor builds the status after each sample and publishes `limits_updated` when the holds (whatever the numbers inside them), the plan's readings shown or the usage changed; at once after a change of the limits or a start. Never for the machine's numbers moving alone, and never for the first status after a start, which is kept to compare with: a client reads the numbers from `GET /v1/limits`. `EventKind::TYPES` has ten entries.
- No text of a turn, no model name and no session id is stored with usage.

## Review Focus

1. **No limit set, on a starved machine with a refusing plan.** With every limit off, a probe reporting CPU at 100 % and nothing free, and a `rejected` plan reading, every queue test of today passes unchanged and nothing is spaced (Task 7 puts that probe and reading under every queue test; Task 8 runs them through the gate and adds `with_every_limit_off_a_starved_machine_and_a_refusing_plan_hold_nothing`).
2. **A reading that cannot be taken, or a disk that hangs.** The probe answers `None`, a repository's folder is gone, a network volume never answers: the limit holds nothing and the sample still ends (Task 6, `a_reading_that_cannot_be_taken_is_null_and_holds_nothing`, `a_disk_that_does_not_answer_is_given_up_on`).
3. **A hold that ends while nobody does anything.** A new day starts, the plan's reset time comes, the minute of spacing passes: the waiting intent starts within one sample with no other call, and a local daemon with intents waiting only for a limit does not exit as idle (Task 8, `a_budget_reached_by_a_turn_holds_the_next_until_the_new_day`; Task 9, `an_intent_held_only_by_a_limit_keeps_an_idle_daemon_up`).
4. **A rate-limit line in a shape nobody documented.** The other key spelling, a reset in milliseconds, an unknown status, an empty object, a reset 30 days ahead: the line is read or skipped, never fails a turn, and never holds longer than 30 minutes without a believable reset (Task 3 parser tests, Task 5 `an_unbelievable_reset_holds_thirty_minutes`).
5. **Agent defaults from an older app or by hand.** A stored record without `limits`, a `PUT` without `limits`, a `0`, and a value one past either end of its range: read as off, turn every limit off, store `null`, answer 400 `invalid` storing nothing (Task 1, `a_body_without_limits_turns_every_limit_off`, `limits_out_of_range_are_invalid_and_nothing_is_stored`).

## Decisions made while planning

1. **`sysinfo`'s version: 0.31.4, as the coordinator ruled.** The design pins it (the copy already in `Cargo.lock`, through GPUI); decision 10 said the newest that builds, and is amended to "the version already in the lock when there is one". So the lock keeps one copy and nothing is downloaded. A newer version is a change behind the probe's trait.
2. **The probe's methods take `&self`, and the trait is `Send + Sync`** (the design wrote `&mut self` and `Send`). A disk read that hangs must not hold a lock the CPU and memory reads need, and a test keeps a handle on the `ScriptedProbe` it gave the monitor. `SysinfoProbe` keeps its `System` behind its own mutex. Cost if wrong: none outside `limits/`.
3. **One connection point: `AgentService::set_limits`.** The intent service and the scheduler reach the monitor through the agent service they already hold, the route through `AppState.service`; no test that builds services by hand changes unless it wants limits. A router whose agent service has no monitor (only such tests) answers `GET /v1/limits` with 503 `limits_unavailable`; the daemon always connects one.
4. **Recording goes through the monitor** (`record_turn`, `record_polish`, `record_plan`), stamped with its clock, so the rows of a test with a `FixedClock` fall in that clock's periods. Without a monitor nothing is recorded.
5. **Tests move a `FixedClock` and call `sample_now`; they never pause tokio's clock around the monitor.** The store's SQLite connection runs on its own thread, so paused tokio time would jump past its queries. Sample times, spacing and periods all use the wall clock; tokio's clock only paces the sampler. The cadence is covered by a unit test of its counting rule (`Cadence`).
6. **While some limit is on (or the limits cannot be read), the daemon takes one sample before the scheduler's first pass and waits for it** (`sample_at_start`), so memory and disk floors are judged on readings at start. With every limit off nothing is decided on the readings: the start waits for none, and the sampler takes the first at once in the background. `SysinfoProbe::new` takes the starting point the first CPU reading needs; the design's "first CPU call is thrown away" lives there.
7. **CPU is "not available" when its latest sample is.** Otherwise it is the mean of the available samples of the last 60 seconds.
8. **One row per plan window**, replaced by each newer reading; "removed when its reset time passes" is a filter on what the status shows. Equal `seen_at` times are ordered by when the row was written.
9. **Every disk is listed** in the status (the home, then each repository in the store's order), its numbers `null` while its reading is not available; a period's `cost_usd` is `null` when none of its runs reported a cost.
10. **Polish usage is recorded as soon as the structured run returns**, before its output is applied, so a pass whose output is then refused still counts. A structured run that fails reports no usage (the design records usage "after each polish pass that reported usage").
11. **A `result` line reports its usage whether or not it has a session id**; a turn's `TurnCompleted` still needs one, as today.
12. **The start path changes in one line**: `start_reserved` tells the monitor of a start right after `launch_agent` made the agent. The decision itself is the one helper `startable`, which the secrets service can sit beside.
13. **The gate script is named by a path relative to the worktree**, `../../.superpowers/roadmap/gate.sh`, so no home-directory path is written into this public repository.

---

### Task 1: The record and the protocol

The wire types of the whole part, the limits in the agent defaults with their validation, the new event kind, and protocol 3. Nothing measures or holds yet.

**Files:**
- Create: `crates/core/src/limits.rs`
- Modify: `crates/core/src/lib.rs` (`pub mod limits;`, `PROTOCOL = 3`), `crates/core/src/intent.rs` (`AgentDefaults`), `crates/core/src/event.rs` (`LimitsUpdated`, `TYPES`)
- Modify: `crates/server/src/intents.rs` (`AGENT_DEFAULTS_KEY` `pub(crate)`, `stored_agent_defaults`, `agent_defaults`, `set_agent_defaults`)
- Modify: `crates/app/src/model.rs` (the new kind joins the `=> false` arm), `crates/app/src/views/settings/agent_defaults.rs` (a queue-limit change sends the record the model has)
- Modify, to keep compiling: every `AgentDefaults { .. }` literal in `crates/server/tests/queue.rs`, `crates/client/tests/intents.rs`, `crates/app/tests/agent_defaults.rs`, `crates/app/tests/intent_model.rs`, `crates/app/tests/link.rs` (add `..AgentDefaults::default()`)
- Test: `crates/core/src/limits.rs`, `crates/core/src/intent.rs`, `crates/core/src/event.rs`, `crates/server/tests/api.rs`, `crates/app/tests/agent_defaults.rs`

**Interfaces:**
- Produces (all in `smithagents_core::limits`; every struct derives `Debug, Clone, PartialEq, Serialize, Deserialize`, plus what is listed):
  ```rust
  pub const GIB: u64 = 1 << 30;

  #[derive(Default, Eq)] #[serde(default)]
  pub struct Limits {
      pub cpu_max_percent: Option<u8>, pub memory_min_free_gb: Option<u32>,
      pub disk_min_free_gb: Option<u32>, pub tokens_per_day: Option<u64>,
      pub tokens_per_week: Option<u64>, pub hold_on_plan_limit: bool,
  }
  impl Limits {
      pub const CPU_MAX_PERCENT: RangeInclusive<u8> = 10..=99;
      pub const MEMORY_MIN_FREE_GB: RangeInclusive<u32> = 1..=1024;
      pub const DISK_MIN_FREE_GB: RangeInclusive<u32> = 1..=100_000;
      pub const TOKENS: RangeInclusive<u64> = 1_000..=1_000_000_000_000;
      /// Every `Some(0)` read as `None` (off).
      pub fn without_zeros(self) -> Limits;
      /// `without_zeros`, then every value checked against its range; the error is the message above.
      pub fn validated(self) -> Result<Limits, String>;
      /// A CPU, memory or disk limit, or the plan hold, is on: starts are spaced.
      pub fn spaces_starts(&self) -> bool;
  }

  #[derive(Copy, Default)]
  pub struct TurnUsage { pub input_tokens: u64, pub output_tokens: u64,
                         pub cache_creation_tokens: u64, pub cache_read_tokens: u64,
                         pub cost_usd: Option<f64> }
  impl TurnUsage { pub fn counted_tokens(&self) -> u64; } // input + output + cache-write, saturating

  #[derive(Copy, Eq)] #[serde(rename_all = "snake_case")]
  pub enum PlanStatus { Allowed, AllowedWarning, Rejected }

  pub struct RateLimitReading { pub status: PlanStatus, pub window: String,
                                pub resets_at: Option<DateTime<Utc>>, pub utilization: Option<f64> }
  pub struct PlanWindow { pub window: String, pub status: PlanStatus, pub utilization: Option<f64>,
                          pub resets_at: Option<DateTime<Utc>>, pub seen_at: DateTime<Utc> }

  #[derive(Copy, Eq)] pub struct MemoryReading { pub available_bytes: u64, pub total_bytes: u64 }
  #[derive(Copy, Eq)] pub struct DiskReading { pub available_bytes: u64, pub total_bytes: u64 }
  #[derive(Eq)] pub struct DiskStatus { pub repo_id: Option<RepoId>,
                                        pub available_bytes: Option<u64>, pub total_bytes: Option<u64> }
  pub struct MachineStatus { pub cpu_percent: Option<f64>, pub memory: Option<MemoryReading>,
                             pub disks: Vec<DiskStatus> }
  pub struct PeriodUsage { pub from: DateTime<Utc>, pub to: DateTime<Utc>, pub counted_tokens: u64,
                           pub input_tokens: u64, pub output_tokens: u64,
                           pub cache_creation_tokens: u64, pub cache_read_tokens: u64,
                           pub cost_usd: Option<f64>, pub runs: u64 }
  pub struct UsageStatus { pub day: PeriodUsage, pub week: PeriodUsage }

  #[serde(tag = "kind", rename_all = "snake_case")]
  pub enum Hold {
      Plan { window: String, resets_at: Option<DateTime<Utc>>, until: DateTime<Utc> },
      TokensWeek { used: u64, budget: u64, until: DateTime<Utc> },
      TokensDay { used: u64, budget: u64, until: DateTime<Utc> },
      Disk { repo_id: Option<RepoId>, available_bytes: u64, min_free_gb: u32 },
      Memory { available_bytes: u64, min_free_gb: u32 },
      Cpu { percent: f64, max_percent: u8 },
      Spacing { until: DateTime<Utc> },
  }
  impl Hold { /// Every hold but a repository's `disk`.
              pub fn on_every_intent(&self) -> bool; }

  pub struct LimitsStatus { pub at: DateTime<Utc>, pub machine: MachineStatus,
                            pub usage: UsageStatus, pub plan: Vec<PlanWindow>, pub holds: Vec<Hold> }

  // core::intent
  pub struct AgentDefaults { pub queue_limit: Option<u32>, #[serde(default)] pub limits: Limits }
  // core::event
  EventKind::LimitsUpdated(LimitsStatus)   // "limits_updated"; TYPES: [&str; 10]

  // server::intents
  pub(crate) const AGENT_DEFAULTS_KEY: &str = "agent_defaults";
  /// The stored record: none is the default; a queue limit or a limit of 0 reads as off.
  pub(crate) async fn stored_agent_defaults(store: &Store) -> Result<AgentDefaults, StoreError>;
  ```
- Field names are the design's JSON keys (the round-trip tests pin them); keep the fields in the design's order so a serialized status reads like the design's example.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/core/src/limits.rs. STATUS_EXAMPLE is the design's GET /v1/limits example,
  // verbatim; HOLD_EXAMPLES its six other hold objects, verbatim.
  #[test]
  fn the_designs_status_example_reads_and_writes_back_the_same() {
      let example: Value = serde_json::from_str(STATUS_EXAMPLE).unwrap();
      let status: LimitsStatus = serde_json::from_value(example.clone()).unwrap();
      assert_eq!(serde_json::to_value(&status).unwrap(), example);
      assert_eq!(status.holds, [Hold::Cpu { percent: 91.3, max_percent: 85 }]);
      assert_eq!(status.machine.disks[0].repo_id, None);
  }

  #[test]
  fn every_hold_has_the_designs_shape() {
      for json in HOLD_EXAMPLES {
          let value: Value = serde_json::from_str(json).unwrap();
          let hold: Hold = serde_json::from_value(value.clone()).unwrap();
          assert_eq!(serde_json::to_value(&hold).unwrap(), value, "{json}");
      }
      let home = Hold::Disk { repo_id: None, available_bytes: 1, min_free_gb: 1 };
      let repo = Hold::Disk { repo_id: Some(RepoId::new()), available_bytes: 1, min_free_gb: 1 };
      assert!(home.on_every_intent() && !repo.on_every_intent());
  }

  #[test]
  fn limits_are_off_unless_set_and_zero_is_off() {
      assert_eq!(serde_json::from_str::<Limits>("{}").unwrap(), Limits::default());
      let zeros = Limits { cpu_max_percent: Some(0), memory_min_free_gb: Some(0),
          disk_min_free_gb: Some(0), tokens_per_day: Some(0), tokens_per_week: Some(0),
          hold_on_plan_limit: false };
      assert_eq!(zeros.validated(), Ok(Limits::default()));
      assert!(!Limits { tokens_per_day: Some(5_000), ..Default::default() }.spaces_starts());
      assert!(Limits { hold_on_plan_limit: true, ..Default::default() }.spaces_starts());
  }

  #[test]
  fn a_limit_outside_its_range_is_refused_with_its_name_and_range() {
      let one = |f: fn(&mut Limits)| { let mut l = Limits::default(); f(&mut l); l };
      for (limits, field, range) in [
          (one(|l| l.cpu_max_percent = Some(9)), "cpu_max_percent", "10 to 99"),
          (one(|l| l.cpu_max_percent = Some(100)), "cpu_max_percent", "10 to 99"),
          (one(|l| l.memory_min_free_gb = Some(1025)), "memory_min_free_gb", "1 to 1024"),
          (one(|l| l.disk_min_free_gb = Some(100_001)), "disk_min_free_gb", "1 to 100000"),
          (one(|l| l.tokens_per_day = Some(999)), "tokens_per_day", "1000 to 1000000000000"),
          (one(|l| l.tokens_per_week = Some(1_000_000_000_001)), "tokens_per_week", "1000 to 1000000000000"),
      ] {
          assert_eq!(limits.validated(),
                     Err(format!("{field} must be {range} (0 or null turns it off)")));
      }
      // Both ends of every range are accepted: 10, 99, 1, 1024, 1, 100000, 1000, 10^12.
  }

  #[test]
  fn counted_tokens_leave_out_cache_reads() {
      let u = TurnUsage { input_tokens: 2, output_tokens: 13, cache_creation_tokens: 22_678,
                          cache_read_tokens: 12_067, cost_usd: Some(0.0920527) };
      assert_eq!(u.counted_tokens(), 22_693);
  }

  // crates/core/src/intent.rs, in request_and_input_wire_shapes
  assert_eq!(
      serde_json::to_string(&AgentDefaults { queue_limit: Some(3), ..Default::default() }).unwrap(),
      r#"{"queue_limit":3,"limits":{"cpu_max_percent":null,"memory_min_free_gb":null,"disk_min_free_gb":null,"tokens_per_day":null,"tokens_per_week":null,"hold_on_plan_limit":false}}"#
  );
  let old: AgentDefaults = serde_json::from_str(r#"{"queue_limit":3}"#).unwrap();
  assert_eq!(old.limits, Limits::default());

  // crates/core/src/event.rs: every_kind() gains
  // (EventKind::LimitsUpdated(status()), <its pinned JSON>) where status() has one disk,
  // one plan window and one Spacing hold; the two existing tests then cover it and TYPES.

  // crates/server/tests/api.rs
  #[tokio::test]
  async fn agent_defaults_round_trip() {
      // as today, every body now carrying "limits": the GET of a fresh daemon answers
      // {"queue_limit": null, "limits": <all six off>}; a PUT of
      // {"queue_limit": 2, "limits": {"memory_min_free_gb": 4, "hold_on_plan_limit": true}}
      // echoes and stores the six fields with the other four null
  }

  #[tokio::test]
  async fn limits_out_of_range_are_invalid_and_nothing_is_stored() {
      // stored first: {"limits": {"cpu_max_percent": 80}}
      for (field, value) in [("cpu_max_percent", 9u64), ("cpu_max_percent", 100),
                             ("memory_min_free_gb", 1025), ("disk_min_free_gb", 100_001),
                             ("tokens_per_day", 999), ("tokens_per_week", 1_000_000_000_001)] {
          // PUT {"limits": {field: value}} -> 400, error "invalid", message names `field`
          // GET still answers cpu_max_percent 80
      }
      // PUT {"limits": {"cpu_max_percent": 0, "tokens_per_day": 0}} -> 200, both null
  }

  #[tokio::test]
  async fn a_body_without_limits_turns_every_limit_off() {
      // stored first: {"limits": {"memory_min_free_gb": 4}}; PUT {"queue_limit": 3} -> limits all off
  }

  // crates/app/tests/agent_defaults.rs
  #[gpui_kit::test]
  fn choosing_a_queue_limit_keeps_the_limits(cx: &mut TestAppContext) {
      // the model's defaults: queue_limit None, limits { memory_min_free_gb: Some(8), .. }
      // choose 4: calls == [SetDefaults(AgentDefaults { queue_limit: Some(4), limits: <those limits> })]
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core limits 2>&1 | tail -20`. Expected: `unresolved module limits`.

- [ ] **Step 3: Write `core::limits`, `AgentDefaults.limits`, the event kind and `PROTOCOL = 3`** as under Interfaces. `validated` checks the fields in the struct's order and returns the first refusal.

- [ ] **Step 4: The daemon's side.** `stored_agent_defaults` reads the setting (none: the default) and applies `queue_limit.filter(n > 0)` and `Limits::without_zeros`. `IntentService::agent_defaults` returns it. `set_agent_defaults` checks the queue limit as today, then `limits.validated()` (`Err` → `IntentError::Invalid(message)`), and stores `AgentDefaults { queue_limit, limits }`.

- [ ] **Step 5: Keep everything compiling.** The literals listed under Files take `..AgentDefaults::default()`. The app's `model.rs` adds `EventKind::LimitsUpdated(_)` to the arm that returns `false`. `set_queue_limit` in `views/settings/agent_defaults.rs` sends the defaults the model has with `queue_limit` changed (the control is disabled while the model has none).

- [ ] **Step 6: Run the full check.** Expected: clean.

- [ ] **Step 7: Commit** — `feat(core): limits in the agent defaults, the usage and status types, protocol 3`.

---

### Task 2: Migration 0007 and the store

**Files:**
- Create: `crates/server/migrations/0007_limits.sql`
- Modify: `crates/server/src/store.rs`
- Test: `crates/server/src/store.rs` (unit tests)

**Interfaces:**
- Consumes: Task 1's `TurnUsage`, `PeriodUsage`, `PlanWindow`, `PlanStatus`, `AgentDefaults`, `Limits`.
- Produces:
  ```rust
  // server::store
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum RunKind { Turn, Polish }                        // stored 'turn', 'polish'
  #[derive(Debug, Clone, PartialEq)]
  pub struct RunUsageRow { pub kind: RunKind, pub agent_id: Option<AgentId>,
                           pub intent_id: Option<IntentId>, pub ended_at: DateTime<Utc>,
                           pub usage: TurnUsage }
  impl Store {
      pub async fn insert_run_usage(&self, row: &RunUsageRow) -> Result<(), StoreError>;
      /// Every row, oldest `ended_at` first (ties: insertion order).
      pub async fn run_usage_rows(&self) -> Result<Vec<RunUsageRow>, StoreError>;
      /// The sums of the rows with `from <= ended_at < to`, `counted_tokens` by
      /// `TurnUsage::counted_tokens` of the sums; `cost_usd` `None` when no row had one.
      pub async fn usage_between(&self, from: DateTime<Utc>, to: DateTime<Utc>)
          -> Result<PeriodUsage, StoreError>;
      /// Keeps `reading` as its window's newest, replacing the one before.
      pub async fn save_plan_window(&self, reading: &PlanWindow) -> Result<(), StoreError>;
      /// Each window's newest reading, oldest `seen_at` first (ties: the one written first).
      pub async fn plan_windows(&self) -> Result<Vec<PlanWindow>, StoreError>;
  }
  ```
- Storage: times through the store's `ts()` (RFC 3339, nanoseconds, `Z`), so text order is time order and `usage_between` compares text. Token counts are bound as `i64` (`i64::try_from(n).unwrap_or(i64::MAX)`) and a negative one read back is `Corrupt`. `save_plan_window` is an `INSERT OR REPLACE`, so a replaced window's row is written anew and `ORDER BY seen_at, rowid` gives the order above.

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[tokio::test]
  async fn usage_rows_sum_by_period_and_keep_their_agent_and_intent() {
      // rows: a turn of agent A for intent I at 2026-11-28T04:59:59Z (input 1, output 1, cw 1, cr 1, $0.25);
      // a turn of A, no intent, at 05:00:00Z (10, 20, 30, 40, $0.50);
      // a polish run for I at 12:00:00Z (1, 2, 3, 4, no cost);
      // a turn at 2026-11-29T05:00:00Z (100, 100, 100, 100, $1)
      let day = store.usage_between(t("2026-11-28T05:00:00Z"), t("2026-11-29T05:00:00Z")).await.unwrap();
      assert_eq!((day.runs, day.input_tokens, day.output_tokens, day.cache_creation_tokens,
                  day.cache_read_tokens, day.counted_tokens), (2, 11, 22, 33, 44, 66));
      assert_eq!(day.cost_usd, Some(0.5));
      assert_eq!((day.from, day.to), (t("2026-11-28T05:00:00Z"), t("2026-11-29T05:00:00Z")));
      let none = store.usage_between(t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z")).await.unwrap();
      assert_eq!((none.runs, none.counted_tokens, none.cost_usd), (0, 0, None));
      let rows = store.run_usage_rows().await.unwrap();
      assert_eq!(rows[0], RunUsageRow { kind: RunKind::Turn, agent_id: Some(a), intent_id: Some(i),
                                        ended_at: t("2026-11-28T04:59:59Z"), usage: first });
      assert_eq!((rows[2].kind, rows[2].agent_id, rows[2].intent_id), (RunKind::Polish, None, Some(i)));
  }

  #[tokio::test]
  async fn a_plan_window_keeps_its_newest_reading() {
      // five_hour allowed at 14:00, seven_day allowed_warning at 14:10 (utilization and reset None),
      // five_hour rejected at 14:20 (utilization 1.0, reset 17:40)
      let w = store.plan_windows().await.unwrap();
      assert_eq!(w.iter().map(|w| (w.window.as_str(), w.status)).collect::<Vec<_>>(),
                 [("seven_day", PlanStatus::AllowedWarning), ("five_hour", PlanStatus::Rejected)]);
      assert_eq!((w[0].utilization, w[0].resets_at), (None, None));
      // two readings saved with the same seen_at: the one written second comes last
  }

  #[tokio::test]
  async fn a_database_from_before_0007_gains_empty_usage_and_keeps_its_defaults() {
      // migrate the versions below 7 only (as database_from_0001_migrates_without_touching_rows
      // does with version 1, filter `x.version < 7`), store the setting
      // agent_defaults = {"queue_limit":3} by SQL, then Store::open
      let d: AgentDefaults = store.get_setting("agent_defaults").await.unwrap().unwrap();
      assert_eq!(d, AgentDefaults { queue_limit: Some(3), limits: Limits::default() });
      assert_eq!(store.usage_between(t0, t1).await.unwrap().runs, 0);
      assert!(store.plan_windows().await.unwrap().is_empty());
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib usage_rows 2>&1 | tail -20`. Expected: `no method named insert_run_usage`.

- [ ] **Step 3: Write the migration**, exactly the design's two tables and index:

  ```sql
  CREATE TABLE run_usage (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      kind TEXT NOT NULL,
      agent_id TEXT,
      intent_id TEXT,
      ended_at TEXT NOT NULL,
      input_tokens INTEGER NOT NULL,
      output_tokens INTEGER NOT NULL,
      cache_creation_tokens INTEGER NOT NULL,
      cache_read_tokens INTEGER NOT NULL,
      cost_usd REAL
  );
  CREATE INDEX run_usage_ended_at ON run_usage (ended_at);

  CREATE TABLE plan_windows (
      window TEXT PRIMARY KEY NOT NULL,
      status TEXT NOT NULL,
      utilization REAL,
      resets_at TEXT,
      seen_at TEXT NOT NULL
  );
  ```

- [ ] **Step 4: Write the store methods** as under Interfaces. `kind` and `status` are written with the existing `enum_to_str`/`enum_from_str` (`PlanStatus` is serde snake_case; `RunKind` maps by hand to `'turn'`/`'polish'`).

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): the store keeps run usage and the plan's windows (migration 0007)`.

---

### Task 3: The parser and the harness events

**Files:**
- Modify: `crates/server/src/harness/mod.rs`, `crates/server/src/harness/claude_parser.rs`, `crates/server/src/harness/structured.rs`, `crates/server/src/harness/fake.rs`, `crates/server/src/service.rs` (one arm in `drive_turn`)
- Create: `crates/server/tests/fixtures/claude_stream_rate_limited.jsonl`
- Test: `crates/server/src/harness/claude_parser.rs`, `crates/server/src/harness/structured.rs`, `crates/server/tests/claude_harness.rs`

**Interfaces:**
- Consumes: Task 1's `TurnUsage`, `RateLimitReading`, `PlanStatus`.
- Produces:
  ```rust
  // server::harness
  pub enum HarnessEvent { /* as before, and */ Usage(TurnUsage), RateLimit(RateLimitReading) }
  pub struct StructuredResult { pub value: serde_json::Value, pub usage: Option<TurnUsage> } // replaces cost_usd

  // server::harness::claude_parser
  /// A result object's usage: `usage.input_tokens`, `usage.output_tokens`,
  /// `usage.cache_creation_input_tokens`, `usage.cache_read_input_tokens` (a missing or
  /// non-integer count is 0) and `total_cost_usd` (a finite number >= 0, else `None`).
  /// `None` when the object has neither a `usage` object nor a cost.
  pub fn usage_of(result: &Value) -> Option<TurnUsage>;
  /// The reading under a `rate_limit_event` line's `rate_limit_info`; `None` when it
  /// cannot be read (no such object, or a status that is not one of the three).
  pub fn rate_limit_of(line: &Value) -> Option<RateLimitReading>;

  // server::harness::fake (test-util)
  impl FakeHarness {
      /// Every structured result from now on carries `usage`.
      pub fn set_structured_usage(&self, usage: Option<TurnUsage>);
  }
  ```
- The rate-limit rules, exactly the design's table. The camelCase key is read first:

  | Value | Keys | Rule |
  |---|---|---|
  | status | `status` | `allowed`, `allowed_warning`, `rejected`; anything else and the line yields nothing |
  | window | `rateLimitType`, `rate_limit_type` | kept when 1 to 40 of `a-z`, `0-9`, `_`; else (also missing) `"unknown"` |
  | reset | `resetsAt`, `resets_at` | a finite number >= 0 of seconds since 1970, to the millisecond; 10^11 or more is milliseconds; anything else is `None` |
  | share used | `utilization` | a finite number, clamped to 0..=1; else `None` |

- `parse_events`: a `result` line yields `Usage` (when `usage_of` has one) and then `TurnCompleted` (when it has a session id, as today). A `rate_limit_event` line yields `RateLimit` or nothing, with a `debug` log when it cannot be read. `parse_line` keeps returning the first event.

- [ ] **Step 1: Write the failing tests** (in `claude_parser.rs`)

  ```rust
  const RESET: i64 = 1_795_887_600; // 2026-11-28T17:40:00Z

  #[test]
  fn a_result_line_reports_its_usage_before_completing() {
      let line = format!(r#"{{"type":"result","is_error":false,"result":"ok","session_id":"{SID}","total_cost_usd":0.5,"usage":{{"input_tokens":10,"output_tokens":20,"cache_creation_input_tokens":30,"cache_read_input_tokens":40}}}}"#);
      assert_eq!(parse_events(&line).unwrap(), [
          HarnessEvent::Usage(TurnUsage { input_tokens: 10, output_tokens: 20,
              cache_creation_tokens: 30, cache_read_tokens: 40, cost_usd: Some(0.5) }),
          HarnessEvent::TurnCompleted { session_id: SID.into(), is_error: false, result_text: Some("ok".into()) },
      ]);
  }

  #[test]
  fn a_missing_count_is_zero_and_a_line_with_neither_reports_no_usage() {
      // {"usage":{"output_tokens":5}} -> Usage { output 5, the rest 0, cost None }
      // {"total_cost_usd":0.01} only -> Usage { all 0, cost Some(0.01) }
      // neither -> [TurnCompleted] only
      // {"usage":{"input_tokens":-3,"output_tokens":"x"}} -> both counts 0
  }

  #[test]
  fn an_error_result_reports_its_usage_too() {
      // is_error true with usage -> [Usage(..), TurnCompleted { is_error: true, .. }]
  }

  #[test]
  fn a_rate_limit_line_is_read_in_either_spelling() {
      let camel = format!(r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","resetsAt":{RESET},"rateLimitType":"five_hour","utilization":0.97}}}}"#);
      let snake = format!(r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","resets_at":{RESET},"rate_limit_type":"five_hour","utilization":0.97}}}}"#);
      let expected = HarnessEvent::RateLimit(RateLimitReading { status: PlanStatus::Rejected,
          window: "five_hour".into(), resets_at: Some(t("2026-11-28T17:40:00Z")), utilization: Some(0.97) });
      assert_eq!(parse_events(&camel).unwrap(), [expected.clone()]);
      assert_eq!(parse_events(&snake).unwrap(), [expected]);
  }

  #[test]
  fn a_reset_time_in_milliseconds_is_read_as_such() {
      // resetsAt 1795887600000 -> the same 17:40:00Z; 1795887600.5 -> 17:40:00.500Z
  }

  #[test]
  fn what_cannot_be_read_is_left_out() {
      // status "blocked" -> []; {"type":"rate_limit_event"} (the captured fixture's line) -> [];
      // rate_limit_info null or a string -> []
      // window "Five Hour", 41 letters, or missing -> "unknown"; "seven_day_opus" kept
      // reset "soon", -5 or missing -> None; utilization 1.7 -> Some(1.0), -0.2 -> Some(0.0), "x" -> None
  }
  ```

  Update the two fixture tests: `tool_use_fixture_keeps_text_blocks_and_tool_call_in_order` expects `HarnessEvent::Usage(TurnUsage { cost_usd: Some(0.0), ..Default::default() })` just before its `TurnCompleted` (that result line has `"total_cost_usd":0` and no `usage`). `fixture_parses_to_started_then_text_then_completed` collects with `parse_events` and asserts that the event before the last is `Usage(TurnUsage { input_tokens: 2, output_tokens: 13, cache_creation_tokens: 22_678, cache_read_tokens: 12_067, cost_usd: Some(0.0920527) })` (and the fixture's empty `rate_limit_event` line yields nothing).

  In `structured.rs`: `parses_the_verified_shape` asserts `r.usage == Some(TurnUsage { cost_usd: Some(0.007), ..Default::default() })`; a new case with a `usage` object reads its four counts.

  The new fixture, three hand-written lines (a made-up session id; this `result` text is ours, not the CLI's):

  ```
  {"type":"system","subtype":"init","cwd":"/tmp/scratch","session_id":"7c2e4b19-3d5a-4f8e-a6b1-0e9d2c7f4a53","tools":[],"model":"claude-sonnet-5-5"}
  {"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1795887600,"rateLimitType":"five_hour","utilization":1.0},"session_id":"7c2e4b19-3d5a-4f8e-a6b1-0e9d2c7f4a53"}
  {"type":"result","subtype":"error_during_execution","is_error":true,"result":"The plan's limit is reached.","session_id":"7c2e4b19-3d5a-4f8e-a6b1-0e9d2c7f4a53","total_cost_usd":0.0012,"usage":{"input_tokens":3,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":11800}}
  ```

  In `crates/server/tests/claude_harness.rs`:

  ```rust
  #[tokio::test]
  async fn a_refused_turn_reports_the_plan_and_its_usage() {
      // fake-claude with FAKE_CLAUDE_FIXTURE = claude_stream_rate_limited.jsonl
      assert_eq!(events, [SessionStarted { .. }, RateLimit(rejected five_hour, reset 17:40, Some(1.0)),
                          Usage(TurnUsage { input_tokens: 3, cache_read_tokens: 11_800, cost_usd: Some(0.0012), .. }),
                          TurnCompleted { is_error: true, result_text: Some("The plan's limit is reached."), .. }]);
  }
  ```

  `structured_run_passes_flags_and_prompt_on_stdin` asserts `res.usage.and_then(|u| u.cost_usd) == Some(0.007)` in place of `cost_usd`.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib claude_parser 2>&1 | tail -20`. Expected: `no variant named Usage`.

- [ ] **Step 3: The events and the parser** as under Interfaces. `structured::parse_cli_result` fills `usage` with `usage_of` of the same object. `FakeHarness` keeps the usage set by `set_structured_usage` (shared like its scripts) and puts it on every `Ok` structured result.

- [ ] **Step 4: Keep the turn as it is.** `drive_turn` in `service.rs` gains one arm, `HarnessEvent::Usage(_) | HarnessEvent::RateLimit(_) => {}`, which Task 7 replaces; `wait_for_exit` needs no change. `run_pass1` and `run_pass2` still take `.value`.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): the harness reports a run's usage and the plan's rate-limit readings`.

---

### Task 4: The clock and the probe

**Files:**
- Create: `crates/server/src/limits/mod.rs`, `crates/server/src/limits/clock.rs`, `crates/server/src/limits/probe.rs`
- Modify: `crates/server/src/lib.rs` (`pub mod limits;`), `crates/server/Cargo.toml` (`sysinfo`)
- Test: `crates/server/src/limits/clock.rs`, `crates/server/src/limits/probe.rs`

**Interfaces:**
- Consumes: Task 1's `MemoryReading`, `DiskReading`.
- Produces:
  ```rust
  // server::limits::clock (re-exported from server::limits)
  pub trait WallClock: Send + Sync + 'static {
      fn now(&self) -> DateTime<Utc>;
      /// The calendar date of `at` where the clock is.
      fn local_date(&self, at: DateTime<Utc>) -> NaiveDate;
      /// The first moment of local `date`: midnight, or the first time that exists that day.
      fn start_of(&self, date: NaiveDate) -> DateTime<Utc>;
  }
  pub struct SystemClock;                      // chrono::Local
  #[cfg(feature = "test-util")]
  pub struct FixedClock { .. }
  #[cfg(feature = "test-util")]
  impl FixedClock {
      pub fn new(now: DateTime<Utc>, offset: FixedOffset) -> Self;
      pub fn set(&self, now: DateTime<Utc>);
      pub fn advance(&self, by: TimeDelta);
  }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct Period { pub from: DateTime<Utc>, pub to: DateTime<Utc> }
  pub fn day_of(clock: &dyn WallClock, at: DateTime<Utc>) -> Period;
  /// From the start of the Monday of `at`'s local week to the start of the next Monday.
  pub fn week_of(clock: &dyn WallClock, at: DateTime<Utc>) -> Period;
  /// The first moment of `date` that `resolve` (a local-time lookup) says exists:
  /// `Single(t)` is `t`, `Ambiguous(a, b)` is the earlier of `a` and `b` (chrono's
  /// `Local` gives the later first when the clocks go back), and `None` (a gap)
  /// tries each following minute of the day.
  pub fn first_moment(date: NaiveDate,
                      resolve: impl Fn(NaiveDateTime) -> LocalResult<DateTime<Utc>>) -> DateTime<Utc>;

  // server::limits::probe (re-exported)
  pub trait MachineProbe: Send + Sync + 'static {
      /// CPU use of the whole machine since the previous call (or since the probe was
      /// made), as a share of all cores, 0.0 to 100.0. `None`: it cannot be read.
      fn cpu_percent(&self) -> Option<f32>;
      /// Memory a program can still get without swapping, and the machine's memory.
      fn memory(&self) -> Option<MemoryReading>;
      /// Space the daemon's user can still write on the disk that holds `path`, and its size.
      fn disk(&self, path: &Path) -> Option<DiskReading>;
  }
  pub struct SysinfoProbe { .. }
  impl SysinfoProbe { pub fn new() -> Self; }   // takes the CPU starting point
  #[cfg(feature = "test-util")]
  #[derive(Clone, Default)]
  pub struct ScriptedProbe { .. }               // every answer None until set; clones share it
  #[cfg(feature = "test-util")]
  impl ScriptedProbe {
      /// CPU 100 %, memory 0 of 32 GiB free, every disk 0 of 1000 GiB free.
      pub fn starved() -> Self;
      /// CPU 10 %, memory 16 of 32 GiB free, every disk 500 of 1000 GiB free.
      pub fn plenty() -> Self;
      pub fn set_cpu(&self, percent: Option<f32>);
      pub fn set_memory(&self, reading: Option<MemoryReading>);
      /// The answer for every folder that has none of its own.
      pub fn set_disks(&self, reading: Option<DiskReading>);
      pub fn set_disk(&self, folder: &Path, reading: Option<DiskReading>);
      /// Reads of `folder` block, from now until `release_disk(folder)`.
      pub fn hang_disk(&self, folder: &Path);
      pub fn release_disk(&self, folder: &Path);
      /// How many times `disk` was asked about `folder`.
      pub fn disk_reads(&self, folder: &Path) -> usize;
  }
  ```
- `SysinfoProbe`: a `sysinfo::System` behind a `Mutex`; `new` refreshes CPU usage once. `cpu_percent` refreshes CPU usage and reads the global figure: `None` until more than `sysinfo::MINIMUM_CPU_UPDATE_INTERVAL` (200 ms) has passed since the probe was made (a sooner refresh is ignored and the figure is the average since boot), when the CPU list is empty, or when the figure is not finite; else clamped to 0..=100. `memory` refreshes memory: `None` when the total is 0, or when the available and the used memory are both 0 (the starting values a failed first read leaves), else available and total; 0 available with some used is a reading (on macOS the figure is 0 under heavy memory pressure, when a memory floor must hold). `disk` is `fs2::statvfs(path)` (`available_space`, `total_space`), `None` on an error or when the total is 0 (some network and FUSE volumes report zeros). A poisoned mutex is taken over (`unwrap_or_else(|e| e.into_inner())`), as elsewhere in the daemon.
- `SystemClock::start_of` is `first_moment(date, |n| Local.from_local_datetime(&n).map(|t| t.with_timezone(&Utc)))`; `FixedClock` resolves with its offset.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // clock.rs
  #[test]
  fn the_day_and_the_week_of_a_time_west_and_east_of_utc() {
      let west = FixedClock::new(t("2026-11-28T15:04:05Z"), FixedOffset::west_opt(5 * 3600).unwrap());
      let east = FixedClock::new(t("2026-11-28T15:04:05Z"), FixedOffset::east_opt(9 * 3600).unwrap());
      for (clock, at, day, week) in [
          // Monday 00:00:30 local, west
          (&west, "2026-11-30T05:00:30Z", ("2026-11-30T05:00:00Z", "2026-12-01T05:00:00Z"), ("2026-11-30T05:00:00Z", "2026-12-07T05:00:00Z")),
          // Sunday 23:59:30 local, west
          (&west, "2026-11-30T04:59:30Z", ("2026-11-29T05:00:00Z", "2026-11-30T05:00:00Z"), ("2026-11-23T05:00:00Z", "2026-11-30T05:00:00Z")),
          // Monday 00:00:30 local, east
          (&east, "2026-11-29T15:00:30Z", ("2026-11-29T15:00:00Z", "2026-11-30T15:00:00Z"), ("2026-11-29T15:00:00Z", "2026-12-06T15:00:00Z")),
          // Sunday 23:59:30 local, east
          (&east, "2026-11-29T14:59:30Z", ("2026-11-28T15:00:00Z", "2026-11-29T15:00:00Z"), ("2026-11-22T15:00:00Z", "2026-11-29T15:00:00Z")),
      ] {
          assert_eq!(day_of(clock, t(at)), Period { from: t(day.0), to: t(day.1) }, "{at}");
          assert_eq!(week_of(clock, t(at)), Period { from: t(week.0), to: t(week.1) }, "{at}");
      }
  }

  #[test]
  fn where_midnight_does_not_exist_the_day_starts_at_the_first_time_that_does() {
      // a resolver with no local time from 00:00 to 00:59 (and Single(..) at offset -3 h after):
      assert_eq!(first_moment(date(2026, 11, 1), gap_until_one), t("2026-11-01T04:00:00Z"));
      // a resolver where 00:00 is Ambiguous(a, b) or Ambiguous(b, a), a earlier: a
  }

  // probe.rs: the only test that reads the real machine; it decides nothing else.
  #[test]
  fn sysinfo_answers_are_possible() {
      let probe = SysinfoProbe::new();
      let early = probe.cpu_percent();
      // timed after the call: if too little time has passed even now, too little had when it answered
      if probe.made.elapsed() <= MINIMUM_CPU_UPDATE_INTERVAL { assert_eq!(early, None); }
      std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL.saturating_sub(probe.made.elapsed()) + Duration::from_millis(1));
      if let Some(p) = probe.cpu_percent() { assert!((0.0..=100.0).contains(&p)); }
      if let Some(m) = probe.memory() { assert!(m.available_bytes <= m.total_bytes && m.total_bytes > 0); }
      let dir = tempfile::tempdir().unwrap();
      let d = probe.disk(dir.path()).expect("a temporary folder's disk can be read");
      assert!(d.available_bytes <= d.total_bytes);
      assert_eq!(probe.disk(&dir.path().join("gone")), None);
  }

  #[test]
  fn a_scripted_probe_answers_per_folder_and_counts_reads() {
      // set_disks(Some(a)), set_disk(x, Some(b)), set_disk(y, None): x -> b, y -> None, z -> a;
      // disk_reads(x) == 1; a clone shares the answers
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib limits 2>&1 | tail -20`. Expected: `could not find limits`.

- [ ] **Step 3: Add `sysinfo`** to `crates/server/Cargo.toml` at `0.31.4`, as under Global Constraints (`Cargo.lock` keeps its one copy), then write `clock.rs` and `probe.rs` as under Interfaces, and `limits/mod.rs` with the module doc (what the limits are, the words "limit" and "hold") and the re-exports.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(server): a wall clock and a machine probe for the limits`.

---

### Task 5: The rules

Pure functions from readings, limits, usage, plan readings and times to holds. Everything the design's tables decide is here, so it is tested without a store or a task.

**Files:**
- Create: `crates/server/src/limits/rules.rs`
- Modify: `crates/server/src/limits/mod.rs` (`pub mod rules;`, `StartGate`)
- Test: `crates/server/src/limits/rules.rs`

**Interfaces:**
- Consumes: Task 1's types, Task 4's `Period`.
- Produces:
  ```rust
  // server::limits
  #[derive(Debug, Clone, Default, PartialEq)]
  pub struct StartGate {
      /// Holds on every queued intent. Not empty: nothing starts.
      pub all: Vec<Hold>,
      /// Repositories whose disk is under the floor.
      pub repos: HashSet<RepoId>,
  }

  // server::limits::rules
  pub const CPU_WINDOW: TimeDelta;        // 60 s
  pub const SPACING: TimeDelta;           // 60 s
  pub const PLAN_RESET_MAX: TimeDelta;    // 8 days
  pub const PLAN_RETRY_AFTER: TimeDelta;  // 30 min
  pub const PLAN_SHOWN_MAX: TimeDelta;    // 8 days
  pub const DISKS_EVERY: u64;             // 6 samples (30 s at 5 s)

  pub struct Readings<'a> {
      pub cpu_mean: Option<f64>, pub memory: Option<MemoryReading>,
      pub home_disk: Option<DiskReading>, pub repo_disks: &'a [(RepoId, Option<DiskReading>)],
  }
  pub struct Inputs<'a> {
      pub now: DateTime<Utc>, pub limits: &'a Limits, pub machine: Readings<'a>,
      pub plan: &'a [PlanWindow],          // oldest seen_at first, as the store gives them
      pub day: &'a PeriodUsage, pub week: &'a PeriodUsage,
      pub last_start: Option<DateTime<Utc>>, pub started_at: DateTime<Utc>,
  }
  /// The holds, in the order of Global Constraints.
  pub fn holds(inputs: &Inputs<'_>) -> Vec<Hold>;
  /// The plan hold the newest reading makes (the later in `plan` of equal `seen_at`).
  pub fn plan_hold(plan: &[PlanWindow], now: DateTime<Utc>) -> Option<Hold>;
  /// The readings the status shows, by window name.
  pub fn shown_plan(plan: &[PlanWindow], now: DateTime<Utc>) -> Vec<PlanWindow>;
  pub fn split(holds: &[Hold]) -> StartGate;     // by Hold::on_every_intent

  #[derive(Debug, Default)]
  pub struct CpuWindow { .. }
  impl CpuWindow {
      /// Keeps `percent` taken at `at`; drops samples older than CPU_WINDOW before it.
      pub fn push(&mut self, at: DateTime<Utc>, percent: Option<f32>);
      /// `None` when the latest sample is `None` or there is none; else the mean of the
      /// available samples taken after `now - CPU_WINDOW`.
      pub fn mean(&self, now: DateTime<Utc>) -> Option<f64>;
  }
  #[derive(Debug, Default)]
  pub struct Cadence { .. }
  impl Cadence { /// True on the first call and then every DISKS_EVERY-th.
                 pub fn disks_due(&mut self) -> bool; }
  ```
- The holds, one by one (a limit that is off, or a reading that is `None`, holds nothing): `plan` is `plan_hold` when `hold_on_plan_limit`; `tokens_week`/`tokens_day` when the period's `counted_tokens >= budget`, `until` the period's `to`; `disk` of the home when `available_bytes < min * GIB`; `memory` likewise; `cpu` when `cpu_mean > max`; `spacing` when `limits.spaces_starts()` and the later of `last_start` and (with a CPU limit) `started_at` is less than `SPACING` before `now`, `until` that time plus `SPACING`; then each repository's `disk` hold.

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[test]
  fn every_hold_in_the_designs_order() {
      // now 2026-11-28T15:04:05Z; every limit on (cpu 85, memory 4, disk 10, day 5M, week 50M, plan);
      // cpu_mean 91.3; memory 3_328_599_654 of 17_179_869_184; home and repo R at 8_804_682_957;
      // plan: [rejected five_hour seen 14:52, reset 17:40]; day used 5_100_000 (to 2026-11-29T05:00Z),
      // week used 50_200_000 (to 2026-11-30T05:00Z); last_start now - 20 s; started_at now - 1 h
      assert_eq!(holds(&inputs), vec![
          Hold::Plan { window: "five_hour".into(), resets_at: Some(t("2026-11-28T17:40:00Z")), until: t("2026-11-28T17:40:00Z") },
          Hold::TokensWeek { used: 50_200_000, budget: 50_000_000, until: t("2026-11-30T05:00:00Z") },
          Hold::TokensDay { used: 5_100_000, budget: 5_000_000, until: t("2026-11-29T05:00:00Z") },
          Hold::Disk { repo_id: None, available_bytes: 8_804_682_957, min_free_gb: 10 },
          Hold::Memory { available_bytes: 3_328_599_654, min_free_gb: 4 },
          Hold::Cpu { percent: 91.3, max_percent: 85 },
          Hold::Spacing { until: t("2026-11-28T15:04:45Z") },
          Hold::Disk { repo_id: Some(r), available_bytes: 8_804_682_957, min_free_gb: 10 },
      ]);
      assert_eq!(split(&holds(&inputs)).repos, HashSet::from([r]));
      // the same inputs with Limits::default(): no hold at all
  }

  #[test]
  fn a_limit_holds_only_past_its_number() {
      // memory exactly 4 GiB free with floor 4: none; disk likewise; cpu mean exactly 85: none;
      // day used == budget: TokensDay; used == budget - 1: none
  }

  #[test]
  fn a_reading_that_is_not_available_holds_nothing() {
      // every machine limit on, cpu_mean/memory/home/repo all None, no start: no hold
  }

  #[test]
  fn the_newest_plan_reading_decides() {
      // [rejected five_hour 14:00 reset 17:40, allowed seven_day 14:10]: None
      // [allowed five_hour 14:00, allowed_warning seven_day 14:10]: None
      // [allowed seven_day 14:00, rejected five_hour 14:10 reset 17:40], now 17:39:59: Plan until 17:40; now 17:40: None
      // two readings with equal seen_at: the later in the slice decides
  }

  #[test]
  fn an_unbelievable_reset_holds_thirty_minutes() {
      // rejected seen 14:52 with reset None, reset == seen, reset seen + 8 days + 1 s:
      //   Plan { resets_at: None, until: 15:22 }
      // reset seen + 8 days exactly: believed, until it
  }

  #[test]
  fn a_plan_reading_is_shown_until_its_reset_or_for_eight_days() {
      // shown_plan: drops a reading whose reset has passed, and one with no reset seen 8 days ago;
      // the rest by window name
  }

  #[test]
  fn spacing_follows_the_machine_limits_and_the_plan_hold_only() {
      // memory floor, last_start now - 59 s: Spacing { until: last_start + 60 s }; now - 60 s: none
      // only tokens_per_day, last_start now - 1 s: none
      // cpu limit, no start, started_at now - 10 s: Spacing { until: started_at + 60 s }
      // hold_on_plan_limit (no rejected reading), last_start now - 1 s: Spacing
  }

  #[test]
  fn cpu_is_the_mean_of_the_last_minute() {
      // eleven samples of 50.0 then one of 100.0, 5 s apart: mean 54.1666..
      // twelve of 95.0: 95.0; a sample taken more than 60 s before now is left out
      // the latest sample None: None; earlier None samples are skipped in the mean
  }

  #[test]
  fn disks_are_read_on_the_first_sample_and_every_sixth() {
      let mut c = Cadence::default();
      let due: Vec<u32> = (1..=13).filter(|_| c.disks_due()).collect();
      assert_eq!(due, [1, 7, 13]);
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib rules 2>&1 | tail -20`.

- [ ] **Step 3: Write `rules.rs` and `StartGate`** as under Interfaces. Everything in `rules` is `pub` (the monitor of Task 6 is its user).

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(server): the rules that turn readings and limits into holds`.

---

### Task 6: The monitor

**Files:**
- Create: `crates/server/src/limits/monitor.rs`, `crates/server/src/limits/tests.rs`
- Modify: `crates/server/src/limits/mod.rs`
- Test: `crates/server/src/limits/tests.rs` (unit tests of the crate; `ScriptedProbe` and `FixedClock` are on there through the crate's own `test-util` dev-dependency)

**Interfaces:**
- Consumes: Tasks 1, 2, 4 and 5; `stored_agent_defaults` (Task 1).
- Produces:
  ```rust
  // server::limits::monitor (re-exported)
  #[derive(Clone)]
  pub struct LimitsMonitor { .. }
  impl LimitsMonitor {
      pub fn new(store: Store, bus: EventBus, home: PathBuf,
                 probe: Arc<dyn MachineProbe>, clock: Arc<dyn WallClock>) -> Self;
      /// How long a disk read may take before it is given up on (default 2 s).
      pub fn with_disk_timeout(self, timeout: Duration) -> Self;
      /// Takes one sample now (CPU, memory and every disk) and returns once the
      /// status reflects it.
      pub async fn sample_now(&self);
      /// What the monitor knows now, holds included.
      pub async fn status(&self) -> Result<LimitsStatus, StoreError>;
      pub async fn gate(&self) -> Result<StartGate, StoreError>;
      /// An intent's agent was started now: spacing counts from here. Publishes at once.
      pub async fn note_start(&self);
      /// The limits changed: publishes the status at once.
      pub async fn refresh(&self);
  }
  ```
- Behaviour:
  - A sample reads CPU and memory with one `spawn_blocking`, and each disk (the home, then every repository of `store.list_repos()`) with its own `spawn_blocking` under the disk timeout. A read that times out is `None`; while a folder's earlier read is still running, no new read of it starts (it stays `None`). A panic in a read is `None` and is logged.
  - The monitor keeps a `CpuWindow` stamped by the clock, the latest memory reading and the latest reading of each folder. It logs, once each, when a reading becomes not available and when it is available again (`info`, naming CPU, memory, the home or the repository id).
  - `status` reads the limits (`stored_agent_defaults`), `usage_between` of `day_of` and `week_of` the clock's now, `plan_windows`, and the repositories; builds `Inputs`; `holds` and `shown_plan` make the status. The disks are the home, then each current repository, with `null` numbers where there is no reading. `gate` is `split` of the same holds.
  - Publishing (`EventKind::LimitsUpdated`): after a sample, when the holds (compared without the numbers inside them), the plan or the usage differ from the last published status; never when only the machine's numbers differ, and the first status built is kept to compare with, not published. `note_start` and `refresh` publish at once. A change in the holds' kinds is logged at `info` once. A store error while publishing is logged; the next sample tries again.

- [ ] **Step 1: Write the failing tests** (`m` is a monitor over an in-memory store, `ScriptedProbe::plenty()`, a `FixedClock` at `2026-11-28T15:04:05Z` and offset −05:00, and a temporary home; limits are stored with `store.set_setting(AGENT_DEFAULTS_KEY, ..)`)

  ```rust
  #[tokio::test]
  async fn the_status_has_the_latest_readings_and_the_usage_of_the_day_and_the_week() {
      // probe: cpu 42.0, memory 6_549_825_126 of 17_179_869_184, home 128_849_018_880 of
      // 494_384_795_648; a plain repository whose folder reads 85_899_345_920 of 1_000_204_886_016;
      // rows: a turn at 2026-11-28T12:00:00Z, another at 2026-11-24T12:00:00Z
      m.sample_now().await;
      let s = m.status().await.unwrap();
      assert_eq!(s.at, t("2026-11-28T15:04:05Z"));
      assert_eq!(s.machine.cpu_percent, Some(42.0));
      assert_eq!(s.machine.disks.iter().map(|d| d.repo_id).collect::<Vec<_>>(), [None, Some(repo.id)]);
      assert_eq!((s.usage.day.from, s.usage.day.to), (t("2026-11-28T05:00:00Z"), t("2026-11-29T05:00:00Z")));
      assert_eq!((s.usage.week.from, s.usage.week.to), (t("2026-11-23T05:00:00Z"), t("2026-11-30T05:00:00Z")));
      assert_eq!((s.usage.day.runs, s.usage.week.runs), (1, 2));
      assert!(s.plan.is_empty() && s.holds.is_empty());
  }

  #[tokio::test]
  async fn a_reading_that_cannot_be_taken_is_null_and_holds_nothing() {
      // memory floor 4 and disk floor 10; memory 1 GiB, home 5 GiB: Memory and Disk holds
      // probe.set_memory(None), probe.set_disk(home, None), sample: memory None, home numbers
      // None, holds empty; a repository whose folder was deleted holds nothing either
  }

  #[tokio::test]
  async fn a_disk_that_does_not_answer_is_given_up_on() {
      // m.with_disk_timeout(50 ms); disk floor 10; probe.hang_disk(home)
      m.sample_now().await;                 // returns
      let s = m.status().await.unwrap();
      assert!(s.machine.cpu_percent.is_some() && s.machine.memory.is_some());
      assert_eq!(s.machine.disks[0].available_bytes, None);
      assert!(s.holds.is_empty());
      m.sample_now().await;
      assert_eq!(probe.disk_reads(&home), 1, "no second read while the first hangs");
      probe.release_disk(&home);
  }

  #[tokio::test]
  async fn a_repository_under_its_floor_holds_only_its_intents() {
      // disk floor 10; repository L reads 5 GiB, repository M 500 GiB, the home 500 GiB
      let g = m.gate().await.unwrap();
      assert!(g.all.is_empty());
      assert_eq!(g.repos, HashSet::from([l.id]));
  }

  #[tokio::test]
  async fn a_rejected_reading_holds_until_its_reset_also_after_a_restart() {
      // hold_on_plan_limit; store.save_plan_window(rejected five_hour, seen 14:52, reset 17:40)
      let again = LimitsMonitor::new(store.clone(), bus.clone(), home, probe, clock.clone());
      assert_eq!(again.gate().await.unwrap().all, [Hold::Plan { window: "five_hour".into(),
          resets_at: Some(t("2026-11-28T17:40:00Z")), until: t("2026-11-28T17:40:00Z") }]);
      clock.set(t("2026-11-28T17:40:00Z"));
      assert!(again.gate().await.unwrap().all.is_empty());
  }

  #[tokio::test]
  async fn a_start_spaces_the_next_one_while_a_machine_limit_is_on() {
      // memory floor 4, 16 GiB free: note_start; gate.all == [Spacing { until: now + 60 s }];
      // clock + 60 s: open. Only tokens_per_day: note_start, gate open.
      // cpu limit, a new monitor, no start: gate.all == [Spacing { until: its start + 60 s }]
  }

  #[tokio::test]
  async fn each_real_change_publishes_the_status_once() {
      // the bus's limits_updated events, counted, each change sampled twice:
      // first sample_now: 0 (kept, not published); a usage row stored: 1; a plan reading: 2;
      // refresh(): 3; a memory hold begins, its number moves: 4; it ends: 5; note_start(): 6;
      // the minute of spacing passes: 7, whose payload equals m.status() at that time.
      // numbers_that_only_move_publish_nothing: 40 samples, every number moving: 0.
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib limits::tests 2>&1 | tail -20`.

- [ ] **Step 3: Write the monitor** as under Interfaces. A `tokio::sync::Mutex` lets one sample run at a time. The latest readings, the last start and the last published status (with its time) sit behind `std::sync::Mutex`es never held across an `await`; a sample replaces the readings when it ends, so `status` and `gate` (asked under the start lock) never wait for a sample in progress.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(server): the limits monitor samples the machine and answers the gate`.

---

### Task 7: Recording

**Files:**
- Modify: `crates/server/src/limits/monitor.rs` (the three `record_` calls), `crates/server/src/service.rs` (`set_limits`, `limits`, the `drive_turn` arm), `crates/server/src/intents.rs` (`run_pass1`, `run_pass2`)
- Modify, test support: `crates/server/tests/queue.rs` (`GateHarness` reports usage; the fixture connects a monitor), `crates/server/tests/intents.rs` (the fixture connects a monitor), the unit-test fixture of `service.rs`
- Test: `crates/server/src/service.rs`, `crates/server/tests/intents.rs`, `crates/server/tests/queue.rs`

**Interfaces:**
- Consumes: Task 2's `RunUsageRow`, `RunKind`, `save_plan_window`; Task 3's events and `StructuredResult.usage`; Task 6's monitor.
- Produces:
  ```rust
  // server::limits::LimitsMonitor
  /// Saves a turn's usage, stamped with the monitor's clock.
  pub async fn record_turn(&self, agent_id: AgentId, intent_id: Option<IntentId>,
                           usage: &TurnUsage) -> Result<(), StoreError>;
  pub async fn record_polish(&self, intent_id: IntentId, usage: &TurnUsage) -> Result<(), StoreError>;
  /// Saves the reading as its window's newest, `seen_at` the clock's now.
  pub async fn record_plan(&self, reading: &RateLimitReading) -> Result<(), StoreError>;

  // server::service
  impl AgentService {
      /// Connects the limits monitor, which records usage and which the queue asks
      /// (the daemon does this before the scheduler starts).
      pub fn set_limits(&self, monitor: LimitsMonitor);
      pub fn limits(&self) -> Option<LimitsMonitor>;
  }
  ```
- `drive_turn`: `Usage(u)` → `record_turn(id, <the agent's intent_id, read with the agent at the turn's start>, &u)`; `RateLimit(r)` → `record_plan(&r)`. An error is logged at `warn` and the turn goes on; with no monitor nothing happens. `run_pass1`/`run_pass2` keep the structured result, record its usage (when it has one) with `record_polish` before applying its value, and go on whatever recording answers.
- Test support: `GateHarness` gains `report_usage(&self, usage: Option<TurnUsage>)`; while set, each of its turns yields `Usage(u)` before its `TurnCompleted` (both after the gate). The queue fixture (`fx_with`) keeps `probe: ScriptedProbe`, `clock: Arc<FixedClock>` and `limits: LimitsMonitor` on `Fx`: `ScriptedProbe::starved()`, a `FixedClock` at `2026-11-28T15:04:05Z` and offset −05:00, the monitor connected with `agents.set_limits` before `Scheduler::start`, then one `record_plan` of a `rejected` `five_hour` reading with its reset an hour ahead, and one `sample_now`. The intents fixture (`build`) connects a monitor over `ScriptedProbe::plenty()` and a `FixedClock`, kept on its `Fx`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/src/service.rs (the fixture connects a monitor and keeps its clock)
  #[tokio::test]
  async fn a_turn_records_its_usage_and_the_plans_reading() {
      let usage = TurnUsage { input_tokens: 2, output_tokens: 13, cache_creation_tokens: 22_678,
                              cache_read_tokens: 12_067, cost_usd: Some(0.0920527) };
      let reading = RateLimitReading { status: PlanStatus::AllowedWarning, window: "five_hour".into(),
                                       resets_at: Some(t("2026-11-28T17:40:00Z")), utilization: Some(0.82) };
      // script: started("s1"), RateLimit(reading), text("Hi"), Usage(usage), completed("s1", Some("Hi"))
      // a chat agent (no intent) is sent one message; its turn ends Done
      assert_eq!(fx.store.run_usage_rows().await.unwrap(), [RunUsageRow { kind: RunKind::Turn,
          agent_id: Some(agent.id), intent_id: None, ended_at: fx.clock.now(), usage }]);
      assert_eq!(fx.store.plan_windows().await.unwrap(), [PlanWindow { window: "five_hour".into(),
          status: PlanStatus::AllowedWarning, utilization: Some(0.82),
          resets_at: Some(t("2026-11-28T17:40:00Z")), seen_at: fx.clock.now() }]);
  }

  #[tokio::test]
  async fn a_turn_that_ends_in_an_error_records_its_usage_too() {
      // script: started, Usage(u), TurnCompleted { is_error: true, .. }: the agent ends Dead, one row
  }

  // crates/server/tests/intents.rs
  #[tokio::test]
  async fn each_polish_pass_records_its_usage_for_the_intent() {
      // real_fx; h.fake.set_structured_usage(Some(u)); pass 1 with no questions, then empty_pass2():
      // the intent reaches Review
      let rows = fx.store.run_usage_rows().await.unwrap();
      assert_eq!(rows.iter().map(|r| (r.kind, r.agent_id, r.intent_id)).collect::<Vec<_>>(),
                 [(RunKind::Polish, None, Some(id)), (RunKind::Polish, None, Some(id))]);
      // a pass whose output is then refused (unusable output) still leaves its row
  }

  // crates/server/tests/queue.rs (a file database, so a trigger can refuse the rows)
  #[tokio::test]
  async fn usage_that_cannot_be_saved_does_not_fail_the_turn() {
      // triggers refusing INSERT on run_usage and plan_windows (as failed_save_after_the_start_closes_the_agent does);
      // h.report_usage(Some(u)); a chat agent's message: its turn ends Done, its reply is kept,
      // and no row is stored
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib a_turn_records 2>&1 | tail -20`. Expected: `no method named set_limits`.

- [ ] **Step 3: Write the three `record_` calls, `set_limits`/`limits`** (a `std::sync::Mutex<Option<LimitsMonitor>>` in the agent service's `Inner`), **the `drive_turn` arm and the polish recording** as under Interfaces.

- [ ] **Step 4: The fixtures** of `queue.rs` and `intents.rs`, as under Interfaces. Every existing test of both files passes unchanged (Review Focus 1: from Task 8 the queue asks this monitor).

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): every turn and polish run records its usage and the plan's reading`.

---

### Task 8: The queue, Send and waking

**Files:**
- Modify: `crates/server/src/intents.rs` (`startable`, `send_now`, one line in `start_reserved`, `set_agent_defaults`, the module doc), `crates/server/src/queue.rs` (`start_ready`, the module doc), `crates/server/src/limits/monitor.rs` (waiting and the kick)
- Test: `crates/server/tests/queue.rs`, `crates/server/tests/intents.rs`

**Interfaces:**
- Consumes: Task 6's `gate`, `note_start`, `refresh`; Task 7's `AgentService::limits` and the queue fixture.
- Produces:
  ```rust
  // server::intents
  pub(crate) struct Startable {
      /// The queued intents that may start now, oldest first.
      pub now: Vec<IntentId>,
      /// Of the intents that would start now if no limit were set, how many may not.
      pub waiting: usize,
  }
  impl IntentService {
      /// Which of `queued` may start now, as both the scheduler and Send decide it:
      /// `next_startable` with the held folders (no limits), then, when the gate has no
      /// hold on every intent, `next_startable` with the held folders and the gate's
      /// repositories; with a hold on every intent, none. `waiting` counts the ids of the
      /// first list that are not in the second. No monitor: an open gate.
      pub(crate) async fn startable(&self, queued: &[Intent], resolved: &HashSet<IntentId>)
          -> Result<Startable, IntentError>;
  }

  // server::limits::LimitsMonitor
  pub fn set_kicker(&self, kicker: Kicker);
  /// The scheduler's count after a pass (`Startable::waiting`).
  pub fn set_waiting(&self, intents: usize);
  pub fn waiting(&self) -> usize;
  ```
- `Scheduler::start_ready`: with nothing queued it reports `0`; else it asks `startable` before each start, starts `now[0]`, and when `now` is empty reports `waiting` to the monitor (`self.agents.limits()`) and ends the pass. `send_now` starts the intent when `startable(..).now` contains it, else saves it `Queued` as today. A gate that cannot read the store fails the pass or the Send with the store error (Send answers 500 `store_error`, the intent stays `Complete`).
- `start_reserved` calls `note_start` on the monitor right after `launch_agent` returns the agent. `set_agent_defaults` calls `refresh` after storing, before its kick.
- After each sample (`sample_now`, and the sampler of Task 9), while `waiting() > 0`, the monitor kicks the scheduler.
- The module docs of `queue.rs` and `intents.rs` say the limits are a second reason an intent waits, as Global Constraints puts it.

- [ ] **Step 1: Write the failing tests** (queue fixture of Task 7; `f.set_limits(l)` stores `AgentDefaults { queue_limit: None, limits: l }` through `f.svc.set_agent_defaults`; test helpers `gib(free, total)` and `disk_gib(free, total)` build a `MemoryReading` and a `DiskReading` in GiB; a test that needs room first sets `f.probe` to `plenty` values and calls `f.limits.sample_now()`)

  ```rust
  #[tokio::test]
  async fn with_every_limit_off_a_starved_machine_and_a_refusing_plan_hold_nothing() {
      let f = fx().await;
      for slug in ["x", "y", "z"] {
          let i = f.intent(slug, &[]).await;
          assert_eq!(f.svc.send(i.id).await.unwrap().state, IntentState::Sent);
      }
      f.sched().run_pass().await;
      assert_eq!(f.limits.waiting(), 0);
      assert!(f.limits.status().await.unwrap().holds.is_empty());
  }

  #[tokio::test]
  async fn send_under_a_hold_queues_and_the_intent_starts_when_it_ends() {
      // a manual agent's turn is running (h.hold()), then memory 1 of 32 GiB, floor 4, sample_now
      let queued = f.svc.send(x.id).await.unwrap();
      assert_eq!((queued.state, queued.last_start_error), (IntentState::Queued, None));
      f.sched().run_pass().await;
      assert_eq!((f.state(x.id).await, f.limits.waiting()), (IntentState::Queued, 1));
      // the running manual turn is still Working, and its agent takes another message after it
      f.probe.set_memory(Some(gib(8, 32)));
      f.limits.sample_now().await;                 // no other call
      f.wait_sent(x.id).await;
      f.h.release(2);                              // the manual turn ends Done, not stopped
  }

  #[tokio::test]
  async fn starts_are_a_minute_apart_while_a_machine_limit_is_on() {
      // plenty; memory floor 4; send x: Sent; send y, z: Queued; run_pass: waiting 2
      // clock + 59 s, sample_now, run_pass: y Queued
      // clock + 1 s, sample_now: wait_sent(y); z Queued
      // clock + 60 s, sample_now: wait_sent(z)
  }

  #[tokio::test]
  async fn a_token_budget_alone_spaces_nothing() {
      // plenty; tokens_per_day 5_000_000: x, y, z each Sent at their send
  }

  #[tokio::test]
  async fn a_repository_short_of_disk_holds_its_own_intents_and_takes_no_slot() {
      // plenty; a second git repository `other`; the first repository's folder 5 of 1000 GiB;
      // disk floor 10; queue limit 1
      // send a (first repository): Queued; send b (other): Sent; a has no agent
      // the folder back to 500 GiB, clock + 60 s, release b's turn: a Sent
  }

  #[tokio::test]
  async fn a_budget_reached_by_a_turn_holds_the_next_until_the_new_day() {
      f.clock.set(t("2026-11-29T04:59:00Z"));     // 23:59 local
      // tokens_per_day 1000; h.report_usage(input 400, output 700, cache_read 9000)
      // send x: Sent; its turn ends Done; send y: Queued; run_pass: waiting 1
      assert_eq!(f.limits.status().await.unwrap().holds, [Hold::TokensDay { used: 1_100,
          budget: 1_000, until: t("2026-11-29T05:00:00Z") }]);
      f.clock.set(t("2026-11-29T05:00:01Z"));
      f.limits.sample_now().await;                 // nothing else is called
      f.wait_sent(y.id).await;
  }

  #[tokio::test]
  async fn an_intent_waits_for_its_folder_before_it_waits_for_a_limit() {
      // plenty; a plain repository P; a on P Sent with limits off, its turn ended
      // memory 1 GiB, floor 4, sample_now; send b on P: Queued
      f.sched().run_pass().await;
      assert_eq!(f.limits.waiting(), 0, "b waits for the folder, not only for a limit");
      // resolve a: b still Queued, waiting 1
      // memory 8 GiB, clock + 60 s, sample_now: b Sent
  }

  #[tokio::test]
  async fn turning_a_limit_off_starts_waiting_intents_at_once() {
      // memory hold; x Queued; f.set_limits(Limits::default()): wait_sent(x) with no sample
  }

  #[tokio::test]
  async fn a_gate_that_cannot_read_the_store_starts_nothing() {
      // hold_on_plan_limit; a trigger or DROP TABLE plan_windows on the file database
      let err = f.svc.send(x.id).await.unwrap_err();
      assert_eq!(err.code(), "store_error");
      assert_eq!(f.state(x.id).await, IntentState::Complete);
  }

  // crates/server/tests/intents.rs
  #[tokio::test]
  async fn a_polish_pass_runs_while_the_queue_is_held() {
      // the monitor's probe at 1 GiB free, floor 4: create an intent; both passes run, it reaches Review
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test queue send_under_a_hold 2>&1 | tail -20`.

- [ ] **Step 3: `startable`, the scheduler, Send, the start and the defaults** as under Interfaces.

- [ ] **Step 4: Waiting and the kick** in the monitor as under Interfaces. The queue fixture calls `limits.set_kicker(sched.kicker())` after `Scheduler::start` (add it to `fx_with` and to the restart test's second scheduler).

- [ ] **Step 5: Run the full check.** Expected: clean, every queue test of before this plan unchanged (Review Focus 1).

- [ ] **Step 6: Commit** — `feat(server): the queue and Send wait while a limit holds, and wake when it ends`.

---

### Task 9: The daemon runs it

**Files:**
- Modify: `crates/server/src/limits/monitor.rs` (`spawn_sampler`, `SamplerHandle`), `crates/server/src/limits/mod.rs`, `crates/server/src/bin/smithagentsd.rs`
- Test: `crates/server/tests/daemon_process.rs`

**Interfaces:**
- Consumes: Tasks 6 to 8.
- Produces:
  ```rust
  // server::limits
  pub const SAMPLE_EVERY: Duration;          // 5 s
  impl LimitsMonitor {
      /// Samples every SAMPLE_EVERY, the first one period from now (at once when the
      /// monitor has taken no sample yet), the disks when
      /// `Cadence::disks_due`; missed ticks are skipped (`MissedTickBehavior::Skip`).
      /// A sample that panics is logged and the next one runs.
      pub fn spawn_sampler(&self) -> SamplerHandle;
  }
  /// Owns the sampler task: dropping it stops sampling, as `shutdown` does.
  pub struct SamplerHandle { .. }
  impl SamplerHandle { pub async fn shutdown(self); }
  ```
- `smithagentsd::run`, in this order: the monitor over `SysinfoProbe::new()` and `SystemClock`; `service.set_limits(monitor.clone())`; `monitor.sample_at_start()`, which takes one sample and waits for it only while some limit is on (or the limits cannot be read); the intent service and `recover` as today; `Scheduler::start`; `monitor.set_kicker(scheduler.kicker())`; `monitor.spawn_sampler()`. The idle closure adds `monitor.waiting()`. After `serve`, the sampler is shut down before the scheduler.

- [ ] **Step 1: Write the failing test**

  ```rust
  #[tokio::test]
  async fn an_intent_held_only_by_a_limit_keeps_an_idle_daemon_up() {
      // Before the daemon starts, its database holds: a plain repository (a folder that exists),
      // a Queued intent on it with no dependency, agent_defaults
      // {"queue_limit": null, "limits": {"hold_on_plan_limit": true}}, and a rejected
      // five_hour plan window seen now with its reset an hour ahead (Utc::now(); nothing
      // here depends on the machine).
      // spawned with ["--idle-timeout-secs", "1"]
      tokio::time::sleep(Duration::from_secs(4)).await;
      assert!(daemon.exited().is_none(), "exited while an intent waited; log:\n{}", daemon.log_text());
      // the client sets AgentDefaults::default() (every limit off)
      let status = daemon.wait_exit(PATIENCE).await.expect("idle once the intent started");
      assert_eq!(status.code(), Some(0));
      // the intent is Sent in the store
  }
  ```

  And in `limits/tests.rs` (a unit test, real tokio time not paused, no store contention):

  ```rust
  #[tokio::test]
  async fn dropping_the_sampler_stops_it() {
      // spawn_sampler, then drop the handle: the task is aborted (the handle's JoinHandle is_finished
      // after a yield); shutdown() on another returns
  }
  ```

- [ ] **Step 2: Run it and see it fail** — `cargo test -p smithagents-server --test daemon_process idle_daemon_up 2>&1 | tail -20`. Expected: the daemon exits while the intent waits.

- [ ] **Step 3: `spawn_sampler` and the daemon's wiring** as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean, and no test `smithagentsd` left running.

- [ ] **Step 5: Commit** — `feat(server): the daemon samples its machine and stays up for intents a limit holds`.

---

### Task 10: The route and the client call

**Files:**
- Modify: `crates/server/src/api.rs` (`GET /v1/limits`), `crates/client/src/api.rs` (`Client::limits`)
- Modify, test support: `crates/server/tests/api.rs` (the fixture connects a monitor)
- Test: `crates/server/tests/api.rs`, `crates/client/tests/intents.rs`

**Interfaces:**
- Consumes: Task 6's `status`, Task 7's `AgentService::limits`.
- Produces:
  ```rust
  // route: GET /v1/limits -> 200 LimitsStatus (the monitor's status() now)
  //   401 without the token; 500 store_error when the store fails;
  //   503 limits_unavailable, "this daemon does not measure limits", when the agent
  //   service has no monitor (only routers tests build by hand)
  // client
  impl Client { pub async fn limits(&self) -> Result<LimitsStatus, ClientError>; }
  ```
- `GET /v1/health` does not change.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/tests/api.rs; the fixture connects a monitor over ScriptedProbe::default()
  // (nothing readable) and a FixedClock at 2026-11-28T15:04:05Z, offset -05:00, kept on Fx
  #[tokio::test]
  async fn limits_answer_what_the_monitor_knows() {
      let fx = default_fx().await;
      let (status, body) = fx.call(Method::GET, "/v1/limits", None).await;
      assert_eq!(status, StatusCode::OK, "{body}");
      assert_eq!(body["at"], "2026-11-28T15:04:05Z");
      assert_eq!(body["machine"], json!({"cpu_percent": null, "memory": null,
          "disks": [{"repo_id": null, "available_bytes": null, "total_bytes": null}]}));
      assert_eq!(body["usage"]["day"], json!({"from": "2026-11-28T05:00:00Z", "to": "2026-11-29T05:00:00Z",
          "counted_tokens": 0, "input_tokens": 0, "output_tokens": 0, "cache_creation_tokens": 0,
          "cache_read_tokens": 0, "cost_usd": null, "runs": 0}));
      assert_eq!((body["plan"].clone(), body["holds"].clone()), (json!([]), json!([])));
      // cpu 42, memory 6_549_825_126 of 17_179_869_184, home 128_849_018_880 of 494_384_795_648;
      // sample_now; PUT limits {"memory_min_free_gb": 8}
      let (_, body) = fx.call(Method::GET, "/v1/limits", None).await;
      assert_eq!(body["holds"], json!([{"kind": "memory", "available_bytes": 6549825126u64, "min_free_gb": 8}]));
  }
  // and GET /v1/limits joins the list of intent_routes_require_a_token

  // crates/client/tests/intents.rs (a real daemon; nothing decided on the machine's numbers)
  #[tokio::test]
  async fn limits_say_nothing_is_held_and_nothing_used_yet() {
      let fx = start().await;
      let s = fx.client.limits().await.unwrap();
      assert!(s.holds.is_empty() && s.plan.is_empty());
      assert_eq!((s.usage.day.runs, s.usage.week.runs), (0, 0));
      assert!(s.usage.day.from <= s.at && s.at < s.usage.day.to);
      assert_eq!(s.machine.disks[0].repo_id, None);
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test api limits_answer 2>&1 | tail -20`. Expected: 404.

- [ ] **Step 3: The route, its fixture and the client call** as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(server): GET /v1/limits, and the client's call for it`.

---

## After the last task

- Limits work through the API: `PUT /v1/settings/agent-defaults` sets them, `GET /v1/limits` and `limits_updated` show them. The app's half is the next plan.
- The whole-branch review reads the diff against the design's "Worth a test" list and the Review Focus above.
- Nothing is pushed and no pull request is opened.
