# Resource and usage limits (Design)

Status: draft for approval, 2026-11-28. The owner delegated the decisions of
this roadmap; the ones made here are listed at the end for the owner to check.
Plan: `docs/superpowers/plans/2026-11-28-resource-and-usage-limits.md` (not
written yet).
Part C1 of the roadmap in the architecture design
(`2026-11-23-smithagents-architecture-design.md`, "Roadmap after folder
mode"). It stands alone: it builds only on folder mode, which is merged.

Legend: **[owner]** = the owner's words. **[decided]** = settled before this
design, in section 9 of the architecture design and decision 5 of the
roadmap's decision list. **[my call]** = decided here; the owner should check
these (collected at the end).

## Intent

The queue starts an intent's agent as soon as its dependencies are resolved,
its folder is free and a slot is free. It does not look at the machine, or at
what the agents have used. A queue of ten intents starts ten agents on a
machine that is already out of memory, and goes on starting them after the
plan's usage limit is reached, where each one fails at its first request.

The owner asked for this in three sentences: [owner]

- "i would like to add a Resource monitor, cpu, memory and harddrive space
  that can be used to know if a intent needs to be queued"
- "u can add also add agent usage or token use"
- "tokens per day or by week - can we detect reset datetime or current usage
  left?"

So the daemon measures its own machine, records what every turn used, and
reads what the agent CLI says about the plan. The owner sets limits on these,
and while one is crossed, queued intents wait. [decided]

The part is called "limits", not "monitor": chain D has "Monitors and
alerts" for plugin records. [decided]

### The owner's question, answered

"Can we detect reset datetime or current usage left?" For the plan's own
windows: yes, as of the last turn. The agent CLI writes a line into a turn's
output that names a window (five hours, seven days, and so on), the share of
it that is used, when it resets, and whether requests are being allowed.
Nothing documented reads this without running a turn. So:

- Each reading is shown with the time it was read.
- Before any turn has reported, the app says the plan's usage is not known
  yet.
- When a window's reset time has passed, its reading is dropped: nothing is
  known about the new window until a turn reports.
- The CLI gives the share used, not a number of tokens left.

For the owner's own token budget the daemon does the counting, so what is
used, what is left and when the period starts again are always exact.

## Goals

- The owner can set a ceiling on CPU use and floors on free memory and free
  disk space. While one is crossed, queued intents wait. [decided]
- Every turn's and every polish run's tokens and cost are recorded. [decided]
- The owner can set a token budget per day, per week, or both. [owner: "per
  day or by week"; both at once is my call]
- The plan's own windows are shown as last reported, and the owner can have
  the queue wait while the plan refuses requests, until its reset time.
  [decided]
- The app shows the current numbers, and says on a queued intent and in the
  status bar which limit holds it.
- A hold ends by itself when its cause ends, also with the app closed.
- With no limit set, the queue behaves exactly as it does today. [decided:
  "everything is off until set"]

## Non-goals

- Stopping, pausing or slowing a turn that is running.
- Holding a chat message, an agent the owner starts, or a polish run.
- The daemon choosing or tuning a limit, predicting what an agent will use,
  or reserving memory or CPU per agent. [decided: the owner sets the limits]
- A promise that the machine never runs out. A limit decides a start from
  what was measured before it; what the agent then uses is not predicted.
- Reading the plan's usage without a turn.
- A ceiling the owner sets on the plan's windows ("hold at 80% used"), and a
  budget in dollars. The data for both is recorded; each is one more number
  in the gate.
- A history view, charts, usage per agent or per intent on screen, export.
  The rows carry the agent and intent, so a later view needs no migration.
- Limits per repository, per provider or per model; usage per model.
- GPU, network, battery, swap, load average.
- A daemon inside a Linux container, where memory and CPU must come from the
  container's own limits, and Windows. The probe (below) is where they go
  when a daemon runs there (part B1).
- A setting for the time zone or the first day of the week.
- A notification when a hold starts or ends.
- Removing old usage rows.

## Anti-goals

- A running turn stopped, killed or paused because of a limit.
- Anything held, delayed or spaced out by a limit the owner did not set.
- A queue that waits with nothing on screen saying why, or a hold that can
  neither end by itself nor be turned off in Settings.
- A limit whose measurement cannot be read holding the queue.
- With the plan hold on: an intent started into a plan that is known to be
  refusing requests, only to fail.
- The local daemon exiting as idle while intents wait only for a limit.
- A test whose result depends on the numbers of the machine it runs on, or
  that runs a real agent CLI.
- Any text of a turn stored with its usage.

## Constraints

From what is built:

- **Two places decide a start, in the same way.** A scheduler pass
  (`Scheduler::start_ready` in `crates/server/src/queue.rs`) and Send
  (`IntentService::send_now` in `crates/server/src/intents.rs`) both gather
  the queued intents, the resolved ones, the running count, the queue limit
  and the held folders, and ask the pure function `queue::next_startable`.
  Both hold the start lock. A limit must be asked in both.
- **Nothing wakes the scheduler on a clock.** A pass runs at start, on a
  kick, and after `AgentUpdated` and `AgentClosed` events. A hold that ends
  because time passed or the machine calmed down wakes nobody today.
- **The local daemon exits after ten idle minutes**: no client and no turn in
  flight (`lifecycle::IdleMonitor`, fed a count by `smithagentsd.rs`).
- **The harness drops usage.** `harness/claude_parser.rs` reads `session_id`,
  `is_error` and `result` from the `result` line and ignores its `usage` and
  `total_cost_usd`; a `rate_limit_event` line falls to the `_ => Vec::new()`
  arm. `harness/structured.rs` reads `total_cost_usd` of a polish run and
  `IntentService::run_pass1` and `run_pass2` take `.value` and drop it. A
  polish run prints one JSON object, so it has no rate-limit line.
- **The captured fixture** `crates/server/tests/fixtures/claude_stream_hello.jsonl`
  has the rate-limit line once, before the `result` line, with its content
  removed, and a `result` line with `usage` and `total_cost_usd`.
- **Agent defaults are one record.** `AgentDefaults { queue_limit }`
  (`crates/core/src/intent.rs`) is one JSON row of the `settings` table under
  `agent_defaults`, replaced whole by `PUT /v1/settings/agent-defaults`. The
  app sends the whole record (`views/settings/agent_defaults.rs`).
- **The app works out a queued intent's reason itself**
  (`intent_vm::queued_reason`), from the intents, agents and repositories in
  its model. The daemon sends no reason.
- **The status bar's left zone is empty and reserved**
  (`views/status_bar.rs`).
- **An app skips an event type it does not know** (`crates/client/src/api.rs`),
  but its connect fails when any call of its snapshot fails
  (`crates/app/src/link.rs`).
- **`unsafe` is forbidden**, so reading the machine needs a crate. `sysinfo`
  0.31.4 is already in `Cargo.lock`, through GPUI's screen capture. `fs2`
  0.4.3 is already a dependency of the daemon.
- **Version 1 runs on macOS**, on the owner's machine.
- The standing rules: tests never run a real `claude`, `gh`, `mise` or
  `agent-browser`; nothing personal in anything committed.

Facts about the agent CLI, from the Agent SDK's documentation (none was
checked against a real CLI):

- A turn's `stream-json` output can carry a line of type `rate_limit_event`
  whose `rate_limit_info` has a `status` (`allowed`, `allowed_warning`,
  `rejected`), a reset time as a Unix timestamp, a `utilization` from 0 to 1,
  and the window it speaks of (`five_hour`, `seven_day`, `seven_day_opus`,
  `seven_day_sonnet`, `overage`). The spelling of the keys on the wire is not
  documented.
- Every `result` line has `usage` (token counts for the turn) and
  `total_cost_usd`.

## Approaches

Three ways to let a measurement hold the queue:

| | CPU as an average | Numbers on screen | Predicts a new agent's load | Size |
|---|---|---|---|---|
| A. A sampler and a gate | yes | yes | no: starts are spaced | medium |
| B. Measure when a pass has something to start | no: one instant | no | no | small |
| C. Reserve an estimate per agent | yes | yes | yes | large |

- **A** runs one background task that samples the machine on a clock and
  keeps the last minute. The gate reads what the task has, at each pass.
- **B** has no task: a pass that has an intent to start takes a reading
  then. CPU needs two readings some time apart, so the pass would block for
  it, and the answer is an instant, which the owner's limit should not be
  judged on. Nothing is known between passes, so nothing can be shown.
- **C** subtracts an estimate for every agent already started ("an agent
  needs 2 GB") from what is free. It needs an estimate per agent, which the
  owner would have to set or the daemon to learn. The decision is that the
  daemon works nothing out by itself.

**Chosen: A.** [my call] It gives the average the limit needs and the numbers
the owner asked to see. What C predicts, A approximates by spacing starts.

Smaller choices, each with the way not taken:

- **CPU use, not the load average.** The system's one-minute load average is
  already an average, but it counts waiting processes, means different things
  on macOS and Linux, and is not a number people set a limit in. [my call]
- **Calendar periods, not rolling ones.** "The last 24 hours" has no reset
  time to show. A day and a week have one. [my call]
- **The holds are pushed, the numbers polled.** The app keeps its model from
  events, and a change in what holds the queue, the plan or the usage comes
  as one. The machine's numbers move at every sample: the app reads them
  from the route when it connects, 5 seconds later, and then every 15
  seconds while connected, rather than the daemon filling its event log
  with them. [my call]

## The design

### Words

- A **limit** is a number the owner sets. A **hold** is a limit that is
  crossed right now, so queued intents wait.
- A **run** is one call of the agent CLI that reports usage: a turn of an
  agent, or a polish pass.
- **Counted tokens** are the tokens a budget counts (below).
- The **plan** is the owner's subscription or account with the agent's
  provider. Its **windows** are the periods the provider limits usage over.
- 1 GB is 2^30 bytes, for memory and for disk.

### The limits

```rust
// core::limits
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub cpu_max_percent: Option<u8>,
    pub memory_min_free_gb: Option<u32>,
    pub disk_min_free_gb: Option<u32>,
    pub tokens_per_day: Option<u64>,
    pub tokens_per_week: Option<u64>,
    pub hold_on_plan_limit: bool,
}

// core::intent
pub struct AgentDefaults {
    pub queue_limit: Option<u32>,
    #[serde(default)]
    pub limits: Limits,
}
```

On the wire, from `GET` and to `PUT /v1/settings/agent-defaults`:

```json
{"queue_limit": 3,
 "limits": {"cpu_max_percent": 85, "memory_min_free_gb": 4,
            "disk_min_free_gb": 10, "tokens_per_day": 5000000,
            "tokens_per_week": null, "hold_on_plan_limit": true}}
```

| Field | Holds queued intents while | Accepted | Offered in Settings |
|---|---|---|---|
| `cpu_max_percent` | CPU use, averaged over the last minute, is above it | 10 to 99 | 50, 60, 70, 80, 90, 95 |
| `memory_min_free_gb` | free memory is below it | 1 to 1024 | 1, 2, 4, 8, 16, 32 |
| `disk_min_free_gb` | free disk space is below it | 1 to 100000 | 1, 2, 5, 10, 20, 50, 100 |
| `tokens_per_day` | the counted tokens of the day have reached it | 1000 to 10^12 | 1M, 2M, 5M, 10M, 20M, 50M, 100M, 200M, 500M, 1B, 2B, 5B |
| `tokens_per_week` | the counted tokens of the week have reached it | as above | as above |
| `hold_on_plan_limit` | the plan refuses requests | `true`, `false` | Off, On |

- Every limit is off by default: `null`, and `false` for the last. [decided]
  A `0` is stored as `null`, as a queue limit of 0 is today.
- A value outside its range answers 400 `invalid`, with a message that names
  the field and the range, as a queue limit above 64 does today. No new
  error code.
- The limits live in the agent defaults record, so the gate reads its
  numbers from one settings row and the row needs no migration: a stored
  record without `limits` reads as every limit off. [my call] The `PUT`
  still replaces the whole record, so a body without `limits` turns every
  limit off. The app always sends the record it has with one value changed.
- A limit is not checked against the machine: a memory floor above the
  machine's memory is accepted and holds the queue, and the sentence on the
  intent shows both numbers. [my call]
- A changed record takes effect at once: the daemon works the holds out
  again and wakes the scheduler.

### Measuring the machine

A background task in the daemon, the **limits monitor**
(`crates/server/src/limits/`), reads the machine through a probe:

```rust
pub trait MachineProbe: Send + Sync + 'static {
    /// CPU use of the whole machine since the previous call (or since the
    /// probe was made), as a share of all cores, 0.0 to 100.0. `None`: it
    /// cannot be read.
    fn cpu_percent(&self) -> Option<f32>;
    /// Memory a program can still get, and the machine's memory, in bytes.
    fn memory(&self) -> Option<MemoryReading>;
    /// Space the daemon's user can still write on the disk that holds
    /// `path`, and that disk's size, in bytes.
    fn disk(&self, path: &Path) -> Option<DiskReading>;
}
```

- The daemon's probe, `SysinfoProbe`, uses
  `sysinfo = { version = "0.31.4", default-features = false, features = ["system"] }`
  for CPU (`System::refresh_cpu_usage`, `global_cpu_usage`) and memory
  (`refresh_memory`, `available_memory`, `total_memory`), and `fs2::statvfs`
  for a disk (`available_space`, `total_space`). [my call] That version is
  the one the lock file has, so the Cargo workspace keeps one copy; a newer
  one is a change behind the trait. `fs2` asks the file system about the
  path itself, which finding the path's disk in a list of disks does not get
  right on macOS volumes.
- **How often.** [my call] CPU and memory every 5 seconds. Disks every 30
  seconds: the daemon's home (worktrees and the database are there) and the
  folder of every repository of the Workspace. The task runs whether or not
  a limit is set, so the numbers can be shown and a limit that is turned on
  has a full minute behind it. The probe takes the CPU's starting point when
  it is made, and answers none for the first 200 ms after that.
- **What "CPU is busy" means.** [my call] Each sample is the average use of
  all cores over the 5 seconds before it (100 means every core is busy). The
  limit is judged on the mean of the samples of the last 60 seconds. It
  holds while that mean is above the limit.
- **Free memory** is the system's estimate of what a program can still get
  without swapping (`available_memory`): on macOS free, inactive and
  purgeable memory less the compressed pages. The limit is judged on the
  latest sample. [my call] macOS keeps this number low in normal use, which
  is why Settings shows it beside the control.
- **Free disk space** is what the file system says the daemon's user can
  still write, as `df` shows it. Finder shows more, because it counts space
  macOS could purge. The limit is judged on the latest reading. Space below
  the floor at the home holds every intent; at a repository's folder it
  holds that repository's intents. [my call]
- **A reading that cannot be taken** (the probe answers `None`, a folder is
  gone, a disk does not answer in 2 seconds) is "not available". Its limit
  holds nothing. [my call] It is logged once when it starts and once when it
  ends, and Settings says so. The other way, holding until it can be read,
  would stop all queued work on a machine where the number never comes.

### Recording usage

The parser reads two things it ignores today.

From the `result` line: `usage.input_tokens`, `usage.output_tokens`,
`usage.cache_creation_input_tokens`, `usage.cache_read_input_tokens` and
`total_cost_usd`. A count that is missing is 0. A line with neither `usage`
nor `total_cost_usd` reports nothing.

```rust
// core::limits
pub struct TurnUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub cost_usd: Option<f64>,
}
impl TurnUsage {
    /// What a budget counts: input, output and cache-write tokens.
    pub fn counted_tokens(&self) -> u64;
}
```

- The harness reports it as a new event, `HarnessEvent::Usage(TurnUsage)`,
  sent before `TurnCompleted`. [my call: a new variant, so the 25 places
  that build or match `TurnCompleted` stay as they are] A result with
  `is_error` reports its usage too: the tokens were spent.
- `StructuredResult.cost_usd` becomes `usage: Option<TurnUsage>`, read from
  the same keys of the one JSON object.
- The agent service saves a row when a turn's `Usage` arrives; the intent
  service saves one after each polish pass that reported usage.

Stored, in migration `0007`:

```sql
CREATE TABLE run_usage (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,            -- 'turn' or 'polish'
    agent_id TEXT,                 -- the agent of a turn
    intent_id TEXT,                -- the intent polished, or the one the
                                   -- turn's agent was started for
    ended_at TEXT NOT NULL,        -- when the usage was reported, UTC
    input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cache_creation_tokens INTEGER NOT NULL,
    cache_read_tokens INTEGER NOT NULL,
    cost_usd REAL
);
CREATE INDEX run_usage_ended_at ON run_usage (ended_at);
```

- No text of the turn, no model name, no session id.
- **For how long.** [my call] Rows are kept as long as the database is, like
  the chat messages of the same turns: nothing in the store is removed
  today, a row is under 200 bytes, and a year of heavy use is a few
  megabytes.
- A turn that ends with no `result` line (the process died) reports nothing,
  so nothing is recorded for it. The plan's own window still counts it.
- Usage that cannot be saved is logged and the turn goes on.

### The token budget

- **What counts.** [my call] Input, output and cache-write tokens. Cache-read
  tokens are recorded and shown, and are not counted: they are the same
  context read again at every step, are billed at about a tenth, and would
  be nine tenths of the sum, so a budget that counted them would measure how
  many steps the agents took. All four kinds are stored, so changing this is
  one function, `TurnUsage::counted_tokens`.
- **Whose runs count.** [my call] Every run the daemon makes: turns of
  intents' agents, turns of agents the owner chats with, and polish passes.
  They spend the same tokens. Only queued intents are held. [decided]
- **Periods.** [my call] A day runs from midnight to midnight. A week starts
  on Monday at midnight. Both are by the clock and time zone of the machine
  the daemon runs on, which today is the owner's. A run counts in the period
  in which it reported, so a turn that runs across midnight counts wholly in
  the new day. Where a clock change leaves no midnight, the day starts at
  the first time that exists.
- A budget holds while the period's counted tokens have reached it, until
  the period ends. Turns that are running finish, so a period can end above
  its budget.
- Nothing is kept per period: the sums are taken from the rows at each
  check, so a clock or time-zone change needs no repair.

### The plan's own windows

From a `rate_limit_event` line the parser makes
`HarnessEvent::RateLimit(RateLimitReading)`. It reads the object under
`rate_limit_info` and, because the wire's spelling is not documented, every
key in both spellings:

| Value | Keys | Rule |
|---|---|---|
| status | `status` | `allowed`, `allowed_warning` or `rejected`; any other value and the line is skipped |
| window | `rateLimitType`, `rate_limit_type` | kept as written when it is 1 to 40 of `a-z`, `0-9`, `_`; else `unknown` |
| reset time | `resetsAt`, `resets_at` | a number of seconds since 1970; a number of 10^11 or more is taken as milliseconds; a time past the year 9999 (a reset in microseconds is one), which the store could not read back, and anything else is no reset time |
| share used | `utilization` | a finite number, brought into 0 to 1; anything else is not known |

A line that cannot be read is skipped with a debug log. It never fails a
turn.

The daemon keeps the newest reading of each window, in migration `0007`:

```sql
CREATE TABLE plan_windows (
    window TEXT PRIMARY KEY NOT NULL,
    status TEXT NOT NULL,
    utilization REAL,
    resets_at TEXT,
    seen_at TEXT NOT NULL
);
```

They are in the database so that a restart does not forget that the plan is
refusing requests.

- **The hold.** [my call] The `status` is the plan's answer to the latest
  request, so the newest reading of all decides. With `hold_on_plan_limit`
  on, the queue is held while the newest reading is `rejected` and its end
  has not come. Its end is its reset time. A reset time that is missing, not
  after the reading, or more than 8 days after it (the longest window is 7)
  is not believed: the hold then ends 30 minutes after the reading, and the
  next start finds out.
- A newer reading that is not `rejected` ends the hold at once. While the
  queue is held, such a reading can only come from a turn the owner started,
  so the way out of a wrong hold is to message an agent, or to turn the
  setting off.
- When the hold ends at the reset time, the next intent starts. If the plan
  still refuses, that agent's first request fails, its reading is
  `rejected`, and the queue is held again. One start is the cost of finding
  out, since nothing else can ask.
- `allowed_warning` holds nothing. It is shown.
- **When a reading is old.** [my call] For holding, age does not matter: a
  `rejected` reading holds until its end and no longer. For showing, every
  reading has the time it was read, and a reading is removed when its reset
  time passes, or after 8 days when it has none.
- The plan hold is off until the owner turns it on, like every limit.
  [decided]

### Holding the queue

The monitor answers one question for both places that decide a start:

```rust
pub struct StartGate {
    /// Holds on every queued intent. Not empty: nothing starts.
    pub all: Vec<Hold>,
    /// Repositories whose disk is under the floor.
    pub repos: HashSet<RepoId>,
}
impl LimitsMonitor {
    pub async fn gate(&self) -> Result<StartGate, StoreError>;
}
```

- While a limit is on, a scheduler pass asks before each start; with every
  limit off it does not ask. With `all` not empty it starts
  nothing more. Otherwise the repositories in `repos` join the held folders
  that `next_startable` is given, so their intents wait and take no slot.
  `next_startable` keeps its signature.
- Send asks the same way, and with every limit off does not ask either. An
  intent it may not start is saved `Queued`, as Send does today when the
  queue is full. It is not an error.
- `IntentService::start` itself checks no limit, as it checks no dependency
  or slot today.
- Never held: a chat message, an agent the owner starts, a polish pass, a
  turn in flight. [decided]

| Hold | On when | Holds while | Ends |
|---|---|---|---|
| `plan` | `hold_on_plan_limit` | the newest reading is `rejected` | at its reset time, or with a newer reading |
| `tokens_week` | `tokens_per_week` | the week's counted tokens have reached it | when the week ends |
| `tokens_day` | `tokens_per_day` | the day's counted tokens have reached it | when the day ends |
| `disk` | `disk_min_free_gb` | free space is below it: at the home for every intent, at a repository's folder for its intents | when space is freed |
| `memory` | `memory_min_free_gb` | the latest reading is below it | when it is not |
| `cpu` | `cpu_max_percent` | the last minute's mean is above it | when it is not |
| `spacing` | a machine limit or the plan hold | the daemon started an intent's agent less than 60 seconds ago | after 60 seconds |

- **Spacing.** [decided that starts are spaced; the rule is my call] A start
  changes the machine after the decision that allowed it. So while a CPU,
  memory or disk limit or the plan hold is on, the daemon starts at most one
  intent every 60 seconds: one CPU window, two disk readings, and time for
  the new agent's first request to bring back a reading of the plan. With a
  CPU limit on, nothing starts in the daemon's first 60 seconds either,
  until the window is full. A token budget alone spaces nothing: usage is
  known only when a turn ends, which no spacing waits for. With no limit on,
  nothing is spaced.
- **Waking.** After a pass, the scheduler tells the monitor how many intents
  it would have started with no limit. While that number is above zero, the
  monitor kicks the scheduler after every sample, so a hold that ended is
  noticed within 5 seconds, whatever ended it. No timer per hold.
- **Staying alive.** The same number is added to what the idle monitor
  counts as running, so a local daemon does not exit while intents wait only
  for a limit. [my call] It stays for as long as they wait, also for days.
- A change of the holds is logged at info level, once.

### The status

`GET /v1/limits` answers 200 with what the monitor knows now. The example is
from a machine five hours behind UTC, on a Saturday.

```json
{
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
}
```

- `cpu_percent` is the mean of the last minute. It, `memory`, a disk and
  `utilization`, `resets_at` and `cost_usd` are `null` or absent when not
  known. `disks` has the home first (`repo_id: null`), then the
  repositories. `plan` is empty until a turn has reported.
- `holds` lists what holds the queue now, the holds on every intent first,
  in the order of the table above, then the `disk` holds of repositories.
  The other kinds:

```json
{"kind": "plan", "window": "five_hour", "resets_at": "2026-11-28T17:40:00Z",
 "until": "2026-11-28T17:40:00Z"}
{"kind": "tokens_week", "used": 50200000, "budget": 50000000,
 "until": "2026-11-30T05:00:00Z"}
{"kind": "tokens_day", "used": 5100000, "budget": 5000000,
 "until": "2026-11-29T05:00:00Z"}
{"kind": "disk", "repo_id": null, "available_bytes": 8804682957,
 "min_free_gb": 10}
{"kind": "memory", "available_bytes": 3328599654, "min_free_gb": 4}
{"kind": "spacing", "until": "2026-11-28T15:05:00Z"}
```

  A `plan` hold whose reset time was not believed has `resets_at: null` and
  the time the queue tries again in `until`.
- A new event, `limits_updated`, carries the same object. The monitor builds
  the status after each sample. It publishes when the holds (whatever the
  numbers inside them), the plan's readings shown or the usage changed, and
  at once after a change of the limits or a start. A status that differs only
  in the machine's numbers is not published, nor is the first status after
  the daemon starts, which is kept to compare with: the numbers move at every
  sample, and an event for each would fill the events a client replays
  from. A client that shows the numbers reads the route. [my call]
- The route fails only as every route can: 401 without the token, 500
  `store_error`.
- `GET /v1/health` does not change.

### The app

**Settings, "Limits"**, a section of its own, the last, below "Source
repositories". Each control is a menu like the one of "Agents working at
once" in "Agent defaults": the entry "Off" first, the current value checked,
a stored value that is not offered shown as it is. A choice sends the whole
record with one value changed; nothing changes on screen until the daemon
answers; one change is in flight at a time, across both sections, since they
edit one record. [my call on the texts; the section is a call made during
the build, number 20 below]

- Caption of the group: `Hold the queue while`
- `CPU use is above` (the entries read `50%` to `95%`)
- `Free memory is below` (`1 GB` to `32 GB`)
- `Free disk space is below` (`1 GB` to `100 GB`)
- `Tokens used today reach` (`1M` to `5B`)
- `Tokens used this week reach` (`1M` to `5B`)
- `The plan's limit is reached` (`Off`, `On`)
- Help line: `Limits hold queued intents only. A turn that is running is
  never stopped, and agents you start yourself never wait. CPU use is
  averaged over the last minute. With a machine limit or the plan limit on,
  queued intents start at least a minute apart.`
- Help line of the budgets: `Counts input, output and cache-write tokens of
  every turn and polish run. Cache reads are not counted. A day starts at
  midnight and a week on Monday, by the clock of the machine the daemon
  runs on.`

Under them, a block captioned `Now`, drawn from the status while connected:

- `CPU 42% over the last minute`
- `Memory 6.1 GB free of 16 GB`
- `Disk 120 GB free` (the least free of the home and the repositories)
- `Today: 3.2M tokens, est. $41.20, 57 runs`; with a budget,
  `Today: 3.2M of 5M tokens, est. $41.20, 57 runs`
- `This week: 18.9M tokens, est. $212.00, 301 runs`
- One line per window: `5-hour window: 82% used, resets at 12:40 PM, read
  12m ago`. A `rejected` one: `5-hour window: limit reached, resets at
  12:40 PM, read 12m ago`. The names: `five_hour` "5-hour window",
  `seven_day` "7-day window", `seven_day_opus` "7-day Opus window",
  `seven_day_sonnet` "7-day Sonnet window", `overage` "Extra usage",
  `unknown` "Plan"; any other name as written, with spaces for `_`.
- With no reading: `Plan usage: not known yet. The agent reports it with
  each turn.`
- A reading that is not available: `CPU use cannot be read on this machine,
  so its limit is not applied.` (and the same for `Memory`, `Disk space`).
- "est." because the cost is the agent CLI's own figure at list prices,
  which a subscription does not bill.
- A time on another day reads `on Nov 30 at 12:00 AM`.

**The status bar's left zone**, while connected:

- `CPU 42% · Memory 6.1 GB free · Disk 120 GB free`. A number that is not
  available is left out.
- While an intent is Queued and a hold on every intent exists (`spacing`
  aside), the first such hold instead, in the `status-warn` colour:
  `Queue held: the plan's limit is reached until 12:40 PM`,
  `Queue held: this week's token budget is used`,
  `Queue held: today's token budget is used`,
  `Queue held: 8.2 GB of disk space is free`,
  `Queue held: 3.1 GB of memory is free`,
  `Queue held: CPU use is at 91%`.
- The zone is a `Status` node named by its text, like the message in the
  center. A long text is cut with an ellipsis and never moves the center.

**A queued intent's reason** (`queued_reason`). Dependencies come first and
the folder second, as today. Then the first hold of the status that applies
to the intent, with `spacing` after every other: any hold on every intent, or
a `disk` hold of its repository. With none, the slot sentence stays.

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

Times are in the app's own time zone.

### Failures

| What fails | What happens |
|---|---|
| A reading cannot be taken | "not available"; its limit holds nothing; logged once; Settings says so |
| A sample panics | logged; the next sample runs |
| The store fails while the gate is asked (a limit is on; with every limit off it is not asked) | the pass fails and is logged, as a failed pass is today; nothing starts; Send answers 500 `store_error` |
| Usage or a plan reading cannot be saved | logged; the turn goes on |
| A rate-limit line cannot be read | skipped, debug log |
| A limit is out of range | 400 `invalid`; nothing is stored |
| The daemon restarts | samples start again; usage and plan readings are in the database; the 60 seconds since the last start are forgotten |
| The clock or time zone changes | the periods follow the new clock at the next check |
| The machine sleeps | missed samples are skipped, not made up |

## How it is tested

No test reads the machine to decide a result, runs an agent CLI, or waits
for real time.

- **`ScriptedProbe`** (behind the `test-util` feature, like `FakeHarness`):
  a probe whose CPU, memory and disk answers a test sets and changes,
  `None` included.
- **A clock seam**, `WallClock`: the time now, the local date of a time, and
  the first moment of a local date. The daemon's uses `chrono::Local`. The
  tests' `FixedClock` has a time the test sets and a fixed offset.
- **Time between samples** is tokio's, which tests pause and advance; the
  monitor also has a call that takes one sample now and returns when the
  status reflects it, as `SchedulerHandle::run_pass` does for a pass.
- **Rate-limit and usage lines are written by hand** in the form of the
  fixtures: unit tests of the parser for each key spelling and each rule,
  and a new fixture `claude_stream_rate_limited.jsonl` (an init line, a
  `rejected` line, an error result with usage) for `fake-claude`.
- **The queue** is tested as `crates/server/tests/queue.rs` does, with its
  gate harness, a scripted probe and a fixed clock.
- **The app's texts** are pure functions of the status, the limits and the
  time, tested without a window. The Settings controls are tested like the
  queue limit's, through the fake commands.
- `SysinfoProbe` gets one test, which checks only that its answers are
  possible: a share from 0 to 100, free memory not above the total, a
  temporary folder's disk readable.

## Compatibility

- **Protocol: one more than `main`'s at merge time**: 4, since the plugin
  work on `main` raised it to 3 first. [my call] The app now reads
  `GET /v1/limits` (its connect goes on without it when the read fails),
  the status has enums a peer must know, and an older app's `PUT` of agent
  defaults would turn the limits off.
- **What an older app sees.** Its start finds a daemon of another protocol
  and shows the version banner that asks before restarting it, as after
  folder mode. It never attaches to a daemon whose holds it could not
  explain. A newer app that finds an older daemon sees the same banner.
- **Migration `0007`** adds `run_usage` and `plan_windows` and changes no
  existing row. If another branch takes the number first, the file is
  renamed, as the coordination document says.
- **Stored agent defaults** from before read with every limit off.
- A new event type, `limits_updated`; `EventKind::TYPES` has ten.
- One new dependency of the daemon, `sysinfo`, at the version already in the
  lock file.

## Risks and what is not known

- **Does a resumed turn report its own usage, or the session's so far?**
  The design takes the `result` line's `usage` and `total_cost_usd` as the
  turn's own. If they turn out to be the session's running total, the row
  must hold the difference from the agent's previous row; it has the agent,
  so that is a change in one function. One resumed turn on a real CLI, run
  by the owner, settles it.
- **The rate-limit line's spelling is not documented.** Both spellings are
  read. If neither matches, no reading arrives, the app says "not known
  yet", and the plan hold holds nothing.
- **Free memory on macOS** is an estimate and runs low on a healthy machine.
  A floor chosen without looking at the live number can hold the queue for
  good; the sentence on the intent shows both numbers.
- **A hold that never ends** (a full disk, a floor above the machine's
  memory) keeps a local daemon running. It says why on every queued intent.
- **Several daemons on one machine** (part B1) each measure the same
  machine, space their own starts and keep their own budget.

## Suggested split into plans

Two plans, in this order, on the one branch:

1. **The daemon**: the types and the protocol number; migration `0007` and
   the store; the parser and the two harness events; recording in the agent
   and intent services; the monitor (probe, clock, samples, budget, plan
   rule, gate, status); the queue, Send, spacing, waking and the idle
   count; the route, the event and the client call. About eight tasks.
   After it, limits work through the API.
2. **The app**: the link and the model; the texts; the Settings controls;
   the status bar; the queued reason; `docs/limits.md`. About five tasks.

One plan of twelve tasks is possible if a single file is wanted.

## Left to the builder

- The files inside `crates/server/src/limits/`, how the samples of the last
  minute are kept, and whether the sums are cached between samples.
- How a slow disk read is given up on without blocking a sample.
- How the first moment of a local date is found where midnight does not
  exist.
- Whether the monitor is a field of `AppState` or reached through the intent
  service, and how the services are handed it without changing every test
  that builds them (a setter, as `set_scheduler` is).
- The layout of the Settings rows and of the status bar's zone, the element
  ids, and the rounding of the formats, which must give the examples above
  (`42%`, `6.1 GB`, `120 GB`, `3.2M`, `18.9M`, `5B`, `$41.20`, `12m ago`).
- The wording of log lines and of sentences not quoted here.
- The tests, with the cases below.

## Worth a test

- With every limit off: no hold, no spacing, and the queue tests of today
  pass unchanged with a probe that reports a machine with nothing free.
- CPU above the limit for one sample but not on the minute's mean: no hold.
  The mean above it: a hold, which ends when the mean falls.
- Free space under the floor at one repository's folder: its intents wait,
  another repository's intent starts, and the waiting ones take no slot.
- A reading that is not available holds nothing, and its hold ends when a
  reading that was holding becomes not available.
- Three intents ready with a memory floor set and plenty free: they start
  60 seconds apart. With only a token budget set: all at once.
- Send while a hold is on queues the intent and answers 200; a chat message
  and a polish pass go through; a running turn is never stopped.
- A budget reached by a turn that ends: the next intent waits, and starts
  after the period's first moment with no kick from anything else.
- The day and the week of a time, for an offset east and one west of UTC,
  on a Monday just after midnight and a Sunday just before it.
- Polish usage and a chat turn's usage count toward the budget; cache reads
  do not.
- A `rejected` reading holds until its reset time, also across a restart of
  the daemon; one with a reset time 30 days ahead, or none, holds 30
  minutes; a newer `allowed` reading ends the hold at once.
- The rate-limit line in both spellings, with a reset time in milliseconds,
  with an unknown status, and the fixture's empty one, which yields nothing.
- A result line with usage but `is_error`: recorded.
- Intents waiting only for a limit keep the idle monitor from firing.
- A database from before `0007`, and agent defaults stored without
  `limits`, read back.
- A `PUT` with each limit one below and one above its range, and with 0.

## Calls made for the owner (to verify)

1. One background sampler and one gate, asked by the scheduler and by Send
   (approach A).
2. The machine is read with `sysinfo` 0.31.4 and `fs2`, behind a probe that
   tests replace.
3. CPU and memory every 5 seconds, disks every 30. CPU is busy when the mean
   of the last 60 seconds is above the limit; memory and disk are judged on
   the latest reading.
4. Free disk space is checked at the daemon's home, which holds every
   intent, and at each repository's folder, which holds that repository's.
5. The limits, their ranges and the values Settings offers; memory and disk
   in whole GB of 2^30 bytes; no check against the machine's size.
6. The limits are part of the agent defaults record.
7. The daemon measures, and the app shows the numbers, with no limit set.
   Only holding is off until set.
8. A reading that cannot be taken holds nothing.
9. A budget counts input, output and cache-write tokens, not cache reads,
   of every turn and polish run.
10. A day budget and a week budget can both be set. A day starts at
    midnight and a week on Monday, by the daemon machine's clock.
11. Usage rows are kept as long as the database.
12. The plan hold follows the newest reading; a `rejected` one holds until
    its reset time, or 30 minutes when that is missing or unbelievable; a
    later reading that is not `rejected` ends it.
13. The plan hold is off until turned on, like the rest. Turning it on by
    default would stop starts that are sure to fail; it is one default.
14. Starts are 60 seconds apart while a machine limit or the plan hold is
    on, and not otherwise.
15. A local daemon stays running while intents wait only for a limit.
16. The status is one route and one event; the event is never published for
    numbers that only moved, and the app reads the route for those.
17. The protocol number goes up by one.
18. Every text quoted under "The app", and the order in which holds are
    named: plan, week, day, disk, memory, CPU, spacing.
19. Not in this part: a ceiling on the plan's windows, a budget in dollars,
    usage per agent on screen, a time-zone setting.
20. (Made during the build.) The limits are a Settings section of their
    own, "Limits", the last, not rows of "Agent defaults" under "Agents
    working at once". Their six rows, two help lines and the `Now` block
    made "Agent defaults" about 600 px taller and put "Source
    repositories", the section used most, below the fold. They still edit
    the agent defaults record, so one change is in flight for both
    sections.
