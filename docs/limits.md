# Limits

**Limits** let the queue wait while the machine is busy, while your agents have used a token budget, or while the plan you use the agent CLI under refuses requests. A **limit** is a number you set; a **hold** is a limit that is crossed right now, so queued intents wait to start. Nothing that is already running is stopped.

Every limit is off until you set it. With every limit off, starting an intent does not ask the limits anything, so nothing about limits can hold or fail a start, and the queue behaves as it did before there were limits. The daemon still measures the machine, records what every run used and keeps the plan's last readings, so the numbers can be shown before you set anything.

Contents: [setting a limit](#setting-a-limit), [with several runtimes](#with-several-runtimes), [what holds and what never waits](#what-holds-and-what-never-waits), [measuring the machine](#measuring-the-machine), [token budgets](#token-budgets), [the plan's windows](#the-plans-windows), [spacing](#spacing), [what the app shows](#what-the-app-shows), [the API](#the-api), [agents in containers](#agents-in-containers), [not built / known gaps](#not-built--known-gaps).

## Setting a limit

The limits are set in **Settings → Limits**, the last section of Settings, below Source repositories. Under the caption "Hold the queue while", each limit is a menu: **Off** first, then the values offered, the current one checked.

| Control | Values offered | Holds queued intents while |
| --- | --- | --- |
| **CPU use is above** | 50%, 60%, 70%, 80%, 90%, 95% | CPU use, averaged over the last minute, is above it |
| **Free memory is below** | 1 GB, 2 GB, 4 GB, 8 GB, 16 GB, 32 GB | the free memory last measured is below it |
| **Free disk space is below** | 1 GB, 2 GB, 5 GB, 10 GB, 20 GB, 50 GB, 100 GB | the free space last measured is below it: at the daemon's home for every intent, at a repository's folder for that repository's intents |
| **Tokens used today reach** | 1M, 2M, 5M, 10M, 20M, 50M, 100M, 200M, 500M, 1B, 2B, 5B | today's counted tokens have reached it |
| **Tokens used this week reach** | the same | this week's counted tokens have reached it |
| **The plan's limit is reached** | On | the plan's newest reading refuses requests |

A GB is 2^30 bytes, for memory and for disk. A value set through the API reaches the app when it next connects and loads the record again; one the menu does not offer is then shown as it is, with no entry checked, and stays until you pick another.

- **A choice is the daemon's to take.** It sends the whole agent defaults record (the limits and **Agents working at once** of Agent defaults are one record) with that one value changed. Nothing changes on screen until the daemon answers. One change is in flight at a time across both sections: until the answer comes, every limit and **Agents working at once** are disabled, and the one sent shows that it is loading. A refusal, or no answer in time, shows under the control that sent it.
- **Before the daemon's record is loaded**, every limit reads **Unavailable** and is disabled, and the help line says "Not connected to the daemon".
- **A change takes effect at once.** The daemon works out the holds again and runs the queue, so a limit you turn off starts what it held without waiting for the next sample.
- **A limit is not checked against the machine.** A memory floor above the machine's memory is accepted and holds the queue until you change it; the sentence on a queued intent shows both numbers.

The two help lines under the controls:

- "Limits hold queued intents only. A turn that is running is never stopped, and agents you start yourself never wait. CPU use is averaged over the last minute. With a machine limit or the plan limit on, queued intents start at least a minute apart."
- "Counts input, output and cache-write tokens of every turn and polish run. Cache reads are not counted. A day starts at midnight and a week on Monday, by the clock of the machine the daemon runs on."

## With several runtimes

Each runtime has its own daemon ([Workspaces](workspaces.md)), and the limits are that daemon's: it keeps them, its token counts, the plan's readings, its programs' holds ([when a program keeps refusing](agent-programs.md#when-a-program-keeps-refusing)) and **Agents working at once**. A new runtime's daemon starts with every limit off. Two runtimes can work at once, each within its own limits; nothing is shared or added up across them. Two runtimes on this computer read the same machine, so the same CPU, memory or disk limit set in each holds each of their queues while the computer is busy. A token budget or **Agents working at once** counts one daemon only: three runtimes with a budget of 5M tokens a day can use 15M between them. The app shows the limits, the readings and a held queue of the runtime shown only, and a switch of runtime shows those of the other runtime, from its own daemon ([Workspaces](workspaces.md#the-runtime-selector)).

## What holds and what never waits

The daemon asks the limits in both places that decide a start: when the queue looks for an intent to start, and when you press **Send**. A Send while a limit holds queues the intent, as when every slot is taken; it is not an error.

| Hold | On when | Holds | Ends |
| --- | --- | --- | --- |
| `plan` | **The plan's limit is reached** is On | the queued intents of one program, while that program's newest reading is `rejected`; there is one `plan` hold per program whose plan refuses | at its reset time, or with a newer reading of that program that is not `rejected` ([the plan's windows](#the-plans-windows)) |
| `tokens_week` | a weekly budget is set | every queued intent, while the week's counted tokens have reached it | when the week ends |
| `tokens_day` | a daily budget is set | every queued intent, while the day's counted tokens have reached it | when the day ends |
| `disk` (the home) | a disk floor is set | every queued intent, while the home's disk has less free space than the floor | when space is freed |
| `memory` | a memory floor is set | every queued intent, while free memory is below it | when it is not |
| `cpu` | a CPU limit is set | every queued intent, while the last minute's mean is above it | when it is not |
| `spacing` | a CPU, memory or disk limit, or the plan's, is on | every queued intent, for a minute after an intent's agent starts ([spacing](#spacing)) | after 60 seconds |
| `disk` (a repository) | a disk floor is set | that repository's queued intents, while its folder's disk has less free space than the floor | when space is freed |

A repository held by its disk waits as a busy plain folder does: its intents take no slot, and another repository's intent can start. So does an intent whose program a `plan` hold names: it takes no slot, and an intent of another program can start. An intent's program is its own, or else the default program of the agent defaults. The holds on the machine and the token budgets hold every program's intents: a budget counts the runs of every program together, and the machine's CPU, memory and disk are one machine's.

**A program's hold is not one of these.** A program that keeps refusing (a usage limit it reports, a refused sign-in, or two runs in a row that fail before they begin) is held by the daemon whatever the limits are, with every limit off and with no limits monitor connected. It holds that program's queued intents, its messages and its polish passes, ends at its own times, and is listed in the program status (`GET /v1/programs`), never in `holds` below. The `plan` hold above is the plan's own reading, which is a setting; the program hold needs none. Each runtime's daemon keeps its own: [when a program keeps refusing](agent-programs.md#when-a-program-keeps-refusing).

**Never held by a limit:** a turn that is running (it is never stopped, paused or slowed), a chat message, an agent you start yourself, and a polish pass. Only an intent's own start waits. Turns that are running finish, so a day or a week can end above its budget.

**A hold ends by itself.** While a limit keeps intents waiting, the daemon runs the queue again after every sample of the machine, every 5 seconds, so an intent starts within about 5 seconds of its hold ending, whatever ended it (a new day, the plan's reset time, the machine calming down). This happens with the app closed too: a local daemon does not stop as idle while intents wait only for a limit, for as long as they wait.

## Measuring the machine

The daemon samples CPU use and free memory every 5 seconds, and the free space of its disks every 30 seconds, whether or not a limit is set.

- **CPU use.** Each sample is the use of all cores together over the 5 seconds before it, from 0 to 100% (100% means every core is busy). The limit is judged on the mean of the samples of the last 60 seconds, and holds while that mean is above it. It is CPU use, not the system's load average. After the machine has slept for a minute or more, the samples from before are too old to count, so the figure starts again from one fresh sample, and is a minute's mean again once a minute of samples has built up.
- **Free memory** is the memory that can be given to a new program now, without swapping: on macOS, free, inactive and purgeable memory less the compressed pages; on Linux, the kernel's `MemAvailable`. It is about what a free-memory tool reports, and lower than Activity Monitor's "Memory Pressure" suggests: macOS keeps memory in use for caches, so a healthy machine can show little free. Look at the figure in Settings before choosing a floor: one chosen without looking can hold the queue for good. The limit is judged on the latest sample.
- **Free disk space** is what the file system says the daemon's user can still write, as `df` shows it. Finder shows more, because it counts space macOS could purge. Two kinds of folder are read: the daemon's home (`<home>`, the runtime's daemon folder: the app home, `~/.smithagents` or `SMITHAGENTS_HOME` when set, for the built-in Workspace's runtime, and `~/.smithagents/app-workspaces/<id>/` for the runtime on this computer of any other Workspace), where the worktrees and the database are, and the folder of every repository of the daemon (such as `/path/to/repo`). The limit is judged on the latest reading.

**A reading that cannot be taken is not available, and its limit holds nothing.** That is: the system gives no figure, a repository's folder is gone, a disk does not answer within 2 seconds (it is not read again until that read ends), and every reading before the daemon's first sample. The Now block then says "CPU use cannot be read on this machine, so its limit is not applied." (and the same with "Memory", and with "Disk space" when no disk has a reading), and the runtime's popover leaves the number out. The daemon logs once when a reading goes and once when it comes back. The other way, holding until a reading comes, would stop all queued work on a machine where it never comes.

## Token budgets

- **What counts.** Input, output and cache-write tokens. Cache reads are recorded, and the API shows them, but a budget does not count them: they are the same context read again at every step of a turn and would be most of the sum, so a budget that counted them would mostly count how many steps the agents took.
- **Whose runs count.** Every run the daemon makes: every turn of every agent (an intent's agent, or one you chat with) and every polish pass. They spend the same tokens; only queued intents are held.
- **When a run counts.** In the period in which it reported its usage, so a turn that runs across midnight counts wholly in the new day. A turn that ends in an error still counts the usage its result reports, since those tokens were spent. A turn that ends with no result (its process died) reports nothing and is not counted. A polish pass that fails, because the agent CLI reported an error or gave no answer the daemon could read, is not counted; one whose answer the daemon then refuses is.
- **Days and weeks.** A day runs from midnight to midnight, and a week starts on Monday at midnight, by the clock and time zone of the machine the daemon runs on. Where a clock change leaves no midnight, the day starts at the first time that exists. Nothing is kept per period: the sums are taken from the stored runs at every check, so a change of the clock or the time zone needs no repair.
- **The hold** lasts from the moment the period's counted tokens reach the budget until the period ends.

The cost shown beside the tokens reads "est.": it is the agent CLI's own figure at list prices, which a subscription does not bill. It is left out when no run of the period reported one.

## The plan's windows

The agent CLI can write a line into a turn's output that names one of the plan's windows (five hours, seven days, and so on), the share of it that is used, when it resets, and whether requests are allowed (`allowed`, `allowed_warning`, `rejected`). The daemon keeps the newest reading of each window of each program, in its database, and lists each with its program. Each program has a plan of its own, so a reading is never taken for another program's. Until agy's plan run is built, only Claude Code reports windows.

- **Known only as of the last turn.** Nothing reads the plan without running a turn, so the reset time and the share used are what the last turn reported, each shown with when it was read. Before any turn has reported, and again once every reading is too old to show (see old readings, below), the app says "Plan usage: not known yet. The agent reports it with each turn." A polish pass reports no window.
- **The share used, not what is left.** The CLI gives a share of the window, not a number of tokens left.
- **Old readings.** A reading is no longer shown once its reset time has passed, or 8 days after it was read when it has no reset time (or one that is not believed, below).

**The plan hold**, with **The plan's limit is reached** On, follows the newest reading of all of one program's windows, since its status is the plan's answer to that program's latest request. It is a hold of that program: it names the program, and it holds only that program's queued intents, so Claude Code's plan refusing requests never keeps a Codex intent waiting, and the other way round. A program whose newest reading is not `rejected` has no hold:

- It holds while that reading is `rejected`, until its reset time. A reset time that is missing, not after the reading, or more than 8 days after it is not believed: the queue then tries again 30 minutes after the reading.
- A newer reading of the same program that is not `rejected` ends it at once; another program's reading never does. `allowed_warning` holds nothing; it is shown.
- The readings are in the database, so a restart of the daemon does not forget that the plan refuses requests.
- When the hold ends at its reset time, the next intent starts. If the plan still refuses, that agent's first request fails, its reading is `rejected`, and the queue holds again: one start is the cost of finding out, since nothing else can ask.
- **A wrong hold.** While the queue is held no intent starts, so a newer reading comes only from a turn that is already running or one you start: the way out of a hold you think is wrong is to message an agent, or to turn the setting off.

## Spacing

A start changes the machine after the decision that allowed it. So while a CPU, memory or disk limit, or the plan's limit, is on, the daemon starts at most one queued intent a minute: after it starts an intent's agent, the next waits 60 seconds ("Waiting: measuring the machine before the next agent starts."). That is one CPU minute, two readings of the disks, and time for the new agent's first request to bring back a reading of the plan. Each time, the oldest intent that is ready is the one that starts.

- With a CPU limit on, nothing starts in the daemon's first 60 seconds either, until it has a minute of CPU samples.
- A token budget alone spaces nothing: usage is known only when a turn ends, which no spacing waits for. With every limit off, nothing is spaced.
- The daemon forgets when it last started an intent when it restarts.

## What the app shows

**The Now block**, at the end of Settings → Limits, while the app is connected and once the daemon's status is loaded:

- `CPU 42% over the last minute`
- `Memory 6.1 GB free of 16 GB`
- `Disk 120 GB free`: the least free of the home and the repositories that have a reading
- `Today: 3.2M tokens, est. $41.20, 57 runs`, with a budget `Today: 3.2M of 5M tokens, est. $41.20, 57 runs`; `This week: …` the same
- One line per window: `5-hour window: 82% used, resets at 12:40 PM, read 12m ago`, or for a `rejected` one `5-hour window: limit reached, resets at 12:40 PM, read 12m ago` (a share or a reset time that is not known is left out; a reading less than a minute old says "read just now"). The windows are "5-hour window", "7-day window", "7-day Opus window", "7-day Sonnet window", "Extra usage", and "Plan" for one the daemon could not name; any other name as written, with spaces for `_`.

**The runtime's popover**, on the Workspace card at the top of the left pane: the machine's numbers and the queue's hold are the runtime's, so they are shown with it, under the card. It shows when the pointer rests on the runtime's line (under the Workspace's button, and the Runtime selector when the Workspace has two or more runtimes this version can use; in the compact pane, the card itself, or the runtime's own marker) and while that line has the keyboard's focus; Escape closes it ([the card](workspaces.md#the-card-and-the-start-page)). It says, top to bottom: "Runtime: \<shown name\>", and a named runtime's default under it; then, while connected, "Connected" (for a runtime on another machine, "Connected over HTTPS, port 7443", or "Connected through an SSH port-forward" and why), the daemon's version, "Daemon \<version\>, protocol \<number\>", and:

- while an intent is Queued and its program is held by its sign-in ([sign-ins](sign-ins.md#when-a-programs-sign-in-fails); an intent with no program of its own runs the default's), the line of that hold, in the warning colour, before any limits hold: "Queue held: Claude Code's sign-in was refused" (a hold `refused`, `account_on_hold` or `organization`), "Queue held: Claude Code is not signed in" (`signed_out` or `gone`) or "Queue held: Claude Code uses another sign-in" (`other_sign_in`). With several programs held and queued, the first of Claude Code, agy and Codex says it. A program held and not queued, and a hold of `limit` or `failing`, show nothing here;
- while an intent is Queued and a hold on every intent other than `spacing` exists, and no program's sign-in hold is shown above, the first such hold, in the warning colour: "Queue held: the plan's limit is reached until 12:40 PM", "Queue held: this week's token budget is used", "Queue held: today's token budget is used", "Queue held: 8.2 GB of disk space is free", "Queue held: 3.1 GB of memory is free", or "Queue held: CPU use is at 91%". `spacing` alone, or a repository's disk alone, never shows there;
- then the machine's numbers the daemon last measured, one per line: `CPU 42%`, `Memory 6.1 GB free`, `Disk 120 GB free` (the least free disk, as in the Now block), a number that is not available left out;
- "No readings yet." before the daemon's status is known, and also while it is known with no hold to show and no number (on a machine where none of the three can be read, it stays).

The line's description is what the popover says after the line's own text (in the compact pane, the card's is what it says after the Workspace's name), on one line. **The mark**: while the queue is held so, a dot in the warning colour sits at the end of the runtime's line (in the compact pane, at the card's top right), and the names of the runtime's line and of the compact card end with ", queue held", so a hold is seen without opening the popover. The status bar shows none of this; it keeps the app's own message and version.

**A queued intent** says why it waits, on the first of these that applies: its dependencies ("Waiting for a-one to be resolved."); then, on a plain folder, what holds the folder; then its program's sign-in hold, when its program is held by its sign-in (below); then the first hold that applies to it, any hold on every intent or a disk hold of its own repository, with `spacing` after every other; and with none of these, "Waiting for a free agent slot."

The sign-in hold's three sentences, by the hold's reason: "Waiting: Claude Code's sign-in was refused. Sign it in again, then Check now in Sign-ins." (`refused`, `account_on_hold`, `organization`), "Waiting: Claude Code is not signed in. Sign-ins says how." (`signed_out`, `gone`) and "Waiting: Claude Code uses another sign-in than the one assigned. Sign-ins says which." (`other_sign_in`), with the program's name (agy, Codex) in place of Claude Code's. A hold of `limit` or `failing` has no sentence here yet.

| Hold | Sentence |
| --- | --- |
| `plan` | "Waiting: the plan's usage limit is reached. It resets at 12:40 PM." |
| `plan`, no reset time believed | "Waiting: the plan's usage limit is reached. The queue tries again at 12:40 PM." |
| `tokens_week` | "Waiting: this week's token budget (50M) is used. A new week starts on Nov 30 at 12:00 AM." |
| `tokens_day` | "Waiting: today's token budget (5M) is used. A new day starts at 12:00 AM." |
| `disk`, the home | "Waiting: 8.2 GB of disk space is free where SmithAgents keeps its data. The limit is 10 GB." |
| `disk`, its repository | "Waiting: 8.2 GB of disk space is free where this repository is. The limit is 10 GB." |
| `memory` | "Waiting: 3.1 GB of memory is free. The limit is 4 GB." |
| `cpu` | "Waiting: CPU use is at 91%. The limit is 85%." |
| `spacing` | "Waiting: measuring the machine before the next agent starts." |

**Times** are in the app's own time zone, each with the offset the zone has at that moment, so a time after a clock change reads its own hour. A time still to come today reads "at 12:40 PM" (the midnight that ends today too: "at 12:00 AM"); one on another day, or one that has already passed, reads with its date: "on Nov 30 at 12:00 AM", "on Nov 28 at 9:00 AM".

**Numbers.** Memory and disk are in GB of 2^30 bytes, with one decimal under 10 GB ("6.1 GB") and whole from 10 GB up ("120 GB"); tokens with one decimal of K, M or B ("3.2M", "5B"); CPU and the plan's share in whole percent; a cost with two decimals. Beside a limit, a reading is never shown on the other side of it, so a reading that holds never reads as its limit: free memory and disk space are rounded down ("3.9 GB", never "4 GB", under a 4 GB floor), tokens used are rounded down ("4.9M of 5M" while the budget is not reached), and CPU use is kept on its side of the limit ("86%" for 85.3% over an 85% limit; away from it, the nearest percent, "91%"). The Now block, the runtime's popover and the sentences above all read the same way.

**How fresh.** The app reads the daemon's status when it connects, again 5 seconds later (a daemon that has just started has its first CPU figure by then), and then every 15 seconds, and follows the daemon's `limits_updated` events for everything else (the holds, the usage, the plan's readings). So the machine's numbers in the runtime's popover and the Now block can be up to 15 seconds older than what the daemon last measured, while a hold that starts or ends, or a change of the usage or the plan's readings, reaches the app with its event within about 5 seconds: the daemon notices it at its next sample. If the status cannot be read when the app connects, the app connects without it and drops the status it had from before, which may be from a daemon that has restarted since: until a read succeeds it shows what it shows before the first read (no Now block, "No readings yet." in the runtime's popover and no mark, no limit named on a queued intent), and the reads after it keep trying. A read that fails while connected changes nothing: the last status stays.

**While the app is not connected**, the Now block is not drawn, and the runtime's popover says "Connecting…" or "Reconnecting…", and under it the banner's failure when it has one, or "Not connected" and the banner's sentence, in place of the version, the hold and the readings, with no mark on the card. A queued intent still says why it waits, from the last status the app has: the last reason known, which can be out of date. A hold may have ended since, and a time it names may have passed, which then reads with its date ("A new day starts on Nov 29 at 12:00 AM.").

## The API

All routes are on the daemon's loopback port and, for a daemon started with `--listen <ip>:<port>` (a daemon on another machine, with HTTPS), over HTTPS on that address too: the same routes on both, each with the header `Authorization: Bearer <daemon token>`. Errors are JSON: `{"error": "<code>", "message": "<text>"}`.

| Route | What it does |
| --- | --- |
| `GET /v1/settings/agent-defaults` | The agent defaults record, limits included. |
| `PUT /v1/settings/agent-defaults` | Replaces the whole record; answers with what was stored. |
| `GET /v1/limits` | What the daemon knows now: the machine, the usage, the plan's readings and the holds. |

**The record.** The limits are the `limits` object of the agent defaults:

```json
{"queue_limit": 3,
 "limits": {"cpu_max_percent": 85, "memory_min_free_gb": 4,
            "disk_min_free_gb": 10, "tokens_per_day": 5000000,
            "tokens_per_week": null, "hold_on_plan_limit": true}}
```

| Field | Accepted | Off |
| --- | --- | --- |
| `cpu_max_percent` | 10 to 99 | `null` or `0` |
| `memory_min_free_gb` | 1 to 1024 | `null` or `0` |
| `disk_min_free_gb` | 1 to 100000 | `null` or `0` |
| `tokens_per_day`, `tokens_per_week` | 1000 to 1000000000000 | `null` or `0` |
| `hold_on_plan_limit` | `true`, `false` | `false` |

- `queue_limit` is **Agents working at once**: 1 to 64, or `null` or `0` for no limit.
- A `0` is stored as `null`. A value outside its range answers 400 `invalid` and stores nothing, with a message that names the first such field and its range: "cpu_max_percent must be 10 to 99 (0 or null turns it off)". A value that is not of the field's type at all cannot be read: a negative number, a fraction, a `cpu_max_percent` of 256 or more, a memory or disk floor of 2^32 or more, a `hold_on_plan_limit` of `null`, or `"limits": null` answers 400 `bad_request` with "invalid JSON: …", and stores nothing either.
- The `PUT` replaces the whole record: a body without `limits` turns every limit off, and a field missing from `limits` is off. Send the record you read with the one value changed, as the app does. A record stored before there were limits reads as every limit off.

**The status** of `GET /v1/limits`, here from a machine five hours behind UTC, on a Saturday:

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
    {"program": "claude_code", "window": "five_hour", "status": "allowed_warning", "utilization": 0.82,
     "resets_at": "2026-11-28T17:40:00Z", "seen_at": "2026-11-28T14:52:00Z"}
  ],
  "holds": [
    {"kind": "cpu", "percent": 91.3, "max_percent": 85}
  ]
}
```

`holds` lists the limits' holds only: a program's hold is in `GET /v1/programs` ([the program hold](agent-programs.md#when-a-program-keeps-refusing)).

- `cpu_percent` is the mean of the last minute. It, `memory`, a disk's numbers, and a window's `utilization` and `resets_at` are `null` when not known, as is a period's `cost_usd` when no run reported one. `disks` lists the home first (`repo_id: null`), then every repository; a disk that cannot be read has `null` numbers. `plan` is empty until a turn has reported, and again once every reading is too old to show ([the plan's windows](#the-plans-windows)); it is sorted by program (Claude Code, agy, Codex) and then by window name. A reading without a `program` (from an older daemon) is Claude Code's.
- `holds` lists what holds the queue now, in this order: the `plan` holds (one per program, in the order of the programs), `tokens_week`, `tokens_day`, the home's `disk`, `memory`, `cpu`, `spacing`, then the repositories' `disk` holds. The other kinds:

```json
{"kind": "plan", "program": "claude_code", "window": "five_hour", "resets_at": "2026-11-28T17:40:00Z",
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

  A `plan` hold whose reset time was not believed has `resets_at: null`, and `until` is when the queue tries again.
- The route fails only as every route can: 401 `unauthorized` without the token, 500 `store_error`.

**The event.** `limits_updated` on `/v1/events` carries the same object. The daemon publishes it when the holds change (which limits hold, whatever the numbers inside them) and when the plan's readings shown or the usage change, within about 5 seconds: it notices such a change when it works out the status at its next sample, and a turn that records its usage publishes nothing by itself. After a change of the limits or an intent's start it publishes at once. A status that differs only in the machine's numbers is not published, nor is the first one after the daemon starts: the numbers move at every sample. A client that shows them reads the route, as the app does every 15 seconds.

With every limit off, nothing about limits can fail a start. With a limit on, each decision to start reads the usage and the plan's readings from the daemon's database; if that read fails, nothing starts: the queue's pass logs the failure and is run again after the next sample, and a Send answers 500 `store_error`.

To look at it by hand (the daemon writes its port and token to `<home>/run/daemon.json`; `<home>` is the app home for the built-in Workspace's runtime, and `~/.smithagents/app-workspaces/<id>/` for the runtime on this computer of any other Workspace):

```sh
home=${SMITHAGENTS_HOME:-$HOME/.smithagents}
# home=$home/app-workspaces/<id>   # for the runtime on this computer of another Workspace
port=$(jq -r .port "$home/run/daemon.json")
token=$(jq -r .token "$home/run/daemon.json")

curl -s -H "Authorization: Bearer $token" "http://127.0.0.1:$port/v1/limits" | jq .holds
curl -s -H "Authorization: Bearer $token" "http://127.0.0.1:$port/v1/settings/agent-defaults" | jq .
```

Treat the token like a password: it grants full control of the local daemon.

## Agents in containers

An agent that runs in a container counts as a running agent for **Agents working at once**, as any other does. Its container gets at most the memory and CPUs set under Settings → Agent defaults → Isolation ([isolation](isolation.md#limits)). On Docker Desktop the Now block's figures, and the memory and CPU limits above, do not see inside Docker's virtual machine, so those caps are what holds a container there.

## Not built / known gaps

- **No stopping a running turn.** A limit never stops, pauses or slows a turn; it only decides whether a queued intent starts.
- **No promise that the machine never runs out.** A limit decides a start from what was measured before it; what the agent then uses is not predicted, and nothing is reserved per agent.
- **No ceiling on the plan's windows** ("hold at 80% used") **and no budget in dollars.** The data for both is recorded.
- **No history on screen**: no charts, no usage per agent or per intent, no export. The stored runs carry their agent and intent, for a later view. Old runs are never removed.
- **No limits per repository, per provider or per model**, and no usage per model.
- **No setting for the time zone or the first day of the week.** The periods follow the daemon machine's clock.
- **No notification** when a hold starts or ends.
- **No GPU, network, battery, swap or load average.**
- **No container or Windows measurements.** The limits were built for a daemon on macOS. A daemon inside a Linux container reads what the system reports there, not the container's own memory and CPU limits, and Windows is not covered.
- **A turn's usage is taken as its own.** Whether the agent CLI reports a resumed session's running total instead has not been checked against a real CLI.
- **The plan's line is not documented.** The spelling of its keys is not documented, so the daemon reads both `rateLimitType` and `rate_limit_type`, `resetsAt` and `resets_at`. A line it cannot read is skipped; if no line ever reads, the app keeps saying the plan's usage is not known yet, and the plan hold holds nothing.
- **A hold that never ends** (a full disk, a memory floor above the machine's memory) keeps a local daemon running for as long as intents wait for it, and every one of them says why. Change the limit to let them go.

## Manual check before release (for testers)

No automated test reads the real machine to decide anything, or runs a real agent CLI: the tests use a scripted machine, a fixed clock and a fake CLI. After a build, with `SMITHAGENTS_HOME` set to a scratch directory (`/path/to/scratch`), check:

1. The Now block's CPU, memory and disk figures are close to what Activity Monitor and `df -h` show for the home and a repository's folder.
2. After one real turn, the plan's windows show, with a reset time and a share that match what the agent CLI reports; if none shows, record the turn's rate-limit line (without its content) so its spelling can be read.
3. Two turns in one resumed session add up as two turns' usage, not as the session's running total.
4. A memory floor just above the free figure holds a queued intent, the intent and the Workspace card (its mark and its runtime's popover) say so, and it starts within seconds of the floor being turned off.
