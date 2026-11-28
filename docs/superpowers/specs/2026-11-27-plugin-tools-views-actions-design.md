# Plugin Tools, Typed Data, Views, Actions and Monitors (Design)

Status: approved by the owner on 2026-11-28, with the two caps of section
4.13 made configurable. Written 2026-11-27. The picks under "Asked of the
owner" stand until changed.
Marks: [owner] is a decision the owner made on 2026-11-27; [my call] is the
designer's and open to change (collected in section 9).

Parent spec: `docs/superpowers/specs/2026-11-23-smithagents-architecture-design.md`
(sections 4.1 and 4.5). What is built today: `docs/plugins.md`.

Names follow the repository as it is today (`smithagents`). The grouping of a
runtime, repositories, agents, the queue and routines is a **Workspace**; the
parent spec's "Space" means the same thing.

## 1. Intent and why

Today a plugin can do one thing: list records (`sync`), which the daemon
stores. Nothing in the app shows them, a record's `fields` are untyped JSON, a
plugin cannot be asked to do anything, and the icon rail is a fixed list of
three entries in code. The parent spec promises that "a new integration needs
no UI code". This design says how.

The owner wants:

- one plugin to put several tools on the rail (GitHub: pull requests, issues,
  repositories with their branches), each with its own icon;
- records typed well enough that one table renderer serves every plugin;
- plugins that can act, not only list;
- records of different plugins that can be compared and linked;
- monitors and alerts over that data, in the manner of Datadog's;
- none of it tied to how a plugin is implemented, because plugins will be
  REST integrations, WebSocket integrations and command-line tools.

Together these are more than a way to draw tables. In the owner's words,
actions, monitors and alerts "give an agent a rich surface to design custom
views for our Workspace dashboards". Everything a plugin declares is therefore
described in one catalog that the app draws from and an agent composes from
(section 4.12).

The owner's own command-line tools (workbrokr, pritty, storybrokr) must stay
standalone programs that work without SmithAgents. They may gain a "plugin
mode".

Why now: the plugin foundation (contract, hosts, sync, store) is built and a
read-only GitHub plugin exists, but the next item in the parent spec's "After
v1" list (generic bottom-pane views, write-back approval) has no design. What
is decided here shapes the manifest every later plugin is written against.

## 2. Goals, non-goals, anti-goals

Goals

- One plugin can declare several tools; each has a label, an icon and a view.
  [owner]
- A tool's icon is named in the manifest, and shipped as a file in the
  plugin's directory when it is not a catalog icon. [owner]
- Fields carry declared data types. Views declare columns, a default sort and
  the sorts and filters offered, so one generic table renderer draws every
  plugin's data. [owner]
- Plugins declare actions, and the daemon carries them out. [owner]
- One plugin's fields can be mapped onto another's. [owner; that the mapping
  goes through a shared vocabulary is my call]
- Monitors and alerts over plugin data, modelled on Datadog's. [owner]
- Typed data, actions, monitors and alerts are a surface an agent can compose
  dashboard views from. [owner; the catalog and the kinds of binding are my
  call]
- Workspace routines can refer to records. Prompt-based operations are
  triggered by a UI component on a record or a set of records, or by an
  alert. [owner]
- No declaration assumes a command-line integration: the same declarations
  serve REST, WebSocket and command plugins. [owner]
- The GitHub plugin is the first reference: three tools (pull requests,
  issues, repositories with branches). [owner]
- A command-line program can serve as a plugin without depending on
  SmithAgents. [owner raised "plugin mode"; the mechanism is my call]

Non-goals

- Settings and sign-in screens for plugins (parent spec, Settings →
  Integrations). Assumed, not designed here. Until they exist a tool shows the
  plugin's state and the fix in words.
- The dashboard document itself (parent spec 4.7): its tiles, layout,
  versions and how an agent edits it. Section 4.12 defines only what a
  dashboard is composed from.
- The schedule, the left pane's list and the editor of Workspace routines
  (parent spec 4.4). Section 4.13 covers only how a Workspace routine refers
  to records, and prompt-based operations.
- The worktree-provider role: the daemon asking a plugin for an agent's
  worktree. It needs its own design; section 4.6 only keeps it possible.
- Agents triggering plugin actions.
- The WebSocket transport and the streaming log view (the parent spec's
  "streaming-tail kind"). Section 4.8 fixes only what they need from this
  design.
- The `process` host mode, the marketplace and signing.
- Moving the built-in rail entries (Settings, Feedback, Intents) into
  manifests.
- Porting any command-line tool to Rust.

Anti-goals (failure even if it "works")

- A plugin that names a colour, a pixel size or a font.
- An expression or mapping language in the manifest.
- A plugin that has to know another plugin exists.
- A remote write that differs from what the user approved, or that nobody
  approved.
- A plugin that performs a write itself. The daemon sends every request and
  runs every command.
- A monitor that needs a client open to be evaluated.
- A view composed by an agent that can do what the user could not: write
  without approval, read a secret, or run code.
- A command-line tool that stops working without SmithAgents, or that has to
  link SmithAgents code.
- A silent fallback. A declared tool, view, field or action that cannot be
  honoured is reported in the plugin's status, never dropped quietly.

## 3. Constraints (from what is built)

- A plugin reaches the network only through the host's `http` function, and a
  secret never enters a plugin. The HTTP policy is fixed in code: HTTPS on
  port 443, declared hosts only, no loopback or private address.
- Trust follows the host mode. `dylib` and embedded plugins are built-in;
  installed plugins are `wasm` only. Command-line programs are run for
  built-in plugins only.
- The contract crate's rule on change: declarations in the manifest may gain
  fields without a new contract version; the types on the wire and the
  functions a plugin exports change only with it; the daemon loads version N
  and N-1.
- An item is `id`, `title`, `url`, `updated_at`, `version` and `fields` (a
  JSON object of at most 64 KiB). A page that breaks a shape rule is refused
  as a whole.
- The daemon may run on another host than the app (parent spec, after v1), so
  the app gets everything through the API, icons included.
- Every colour is a theme token (parent spec 4.7).
- Tests never run a real command-line tool, never use the network and never
  launch the desktop app. They use fakes and the fixture plugins.
- The shell has no bottom dock yet, and the parent spec lists the dock layout
  as a risk to check.

## 4. Design

### 4.1 Words

| Word | Meaning here |
| --- | --- |
| Tool | An entry on the icon rail that opens a view. Declared by a plugin, or built into the app. |
| Command | A command-line program the daemon runs for a plugin. |
| Resource | A kind of record a plugin provides (`issue`). |
| Field | A named, typed value on a record. |
| View | How a tool shows one resource, and optionally its children. |
| Action | A named operation with an effect. A plugin action is declared by a plugin; a host action is built into the product. |
| Workspace routine | A named prompt of the Workspace, sent to a new agent on demand or on a schedule: the parent spec's routine. It can refer to records (section 4.13). |
| Prompt-based operation | A prompt sent to a new agent, triggered by a UI component on a record or a set of records, or by an alert (section 4.13): the parent spec's "action prompt". "Operation" for short where the meaning is plain. |
| Role, shape, category | The shared vocabulary of section 4.5. |
| Binding | How a declaration is fulfilled: by the plugin's code, or by a command. |

Two renames follow from this table [my call]:

- The manifest's `[[tools]]` (command-line programs) becomes `[[commands]]`,
  and `from_tool` becomes `from_command`. "Tool" is the app's word for a rail
  entry (the Intent tool, the Feedback tool), and it is the word the owner
  uses for what a plugin provides. The API route
  `/v1/plugins/{id}/tools/{name}/install` and the error codes `tool_not_found`
  and `tool_failed` change with it (`commands`, `command_not_found`,
  `command_failed`). No alias is kept: only the GitHub, feedback and fixture
  manifests use the old key, and they change in the same commit.
- The parent spec's "action prompts" are prompt-based operations here, and its
  "row actions" are simply the actions that apply to a row.

### 4.2 Tools and icons

```toml
icon = { file = "icons/github.svg" }   # optional: the plugin's own icon

[[tools]]
id = "pulls"
label = "Pull requests"
icon = "git-pull-request"              # optional
placement = "bottom"                   # "bottom" (default) or "right"
view = "pulls"                         # or: resource = "pull_request"
```

- A plugin declares up to 16 tools. `id` matches `^[a-z][a-z0-9-]{0,31}$` and
  is unique in the plugin. The tool's full id is `<plugin id>:<tool id>`
  (`github:pulls`); the app saves it as the open tool, so it never changes
  once shipped.
- A tool names exactly one of `view` (the id of a `[[views]]` entry) or
  `resource` (a kind; the tool then gets that resource's default view, section
  4.4).
- **Icon, two forms.** A string is a name from the built-in catalog, in the
  catalog's own spelling (Lucide, kebab case). A table `{ file = "..." }` is
  an SVG file in the plugin's directory.
- **Icon files.** A relative path inside the plugin's directory with no `..`;
  the same ownership and permission checks as the entry file; at most 32 KiB.
  The daemon checks the file when it loads the plugin and refuses one that
  holds anything but plain shapes: no `script`, `foreignObject`, `image` or
  `style`, and no reference that does not start with `#`. The app draws it as
  one shape in the theme's icon colour; colours in the file are ignored.
- **Fallback.** A tool without an icon uses the plugin's; a plugin without one
  uses the app's generic plugin icon. A refused file falls back the same way,
  and the plugin's status says which file was refused and why. The catalog
  lives in the app, not in the daemon: the daemon checks only that a catalog
  name is well formed, and the app draws the fallback for a name it does not
  have.
- **On the rail.** Plugin tools form their own group below the built-in
  entries, plugins in order of `name`, tools in manifest order. A disabled
  plugin's tools are hidden. A plugin that is not `ready` keeps its tools,
  marked, and the view shows its state and the fix.
- **Placement.** `bottom` opens the view in the bottom pane, the parent spec's
  home for integration tools. `right` is for small tools.
- The built-in entries stay in code.

### 4.3 Typed fields

A resource may declare its fields. A resource that declares none behaves as
today.

```toml
[[resources]]
kind = "issue"
label = "Issues"
interval_secs = 300
shape = "ticket"                 # optional, section 4.5

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"                  # optional, section 4.5
sortable = true                  # default false
filterable = true                # default false
values = [
  { value = "open",        label = "Open",        tone = "ok",      category = "todo" },
  { value = "completed",   label = "Completed",   tone = "neutral", category = "done" },
  { value = "not_planned", label = "Not planned", tone = "neutral", category = "dropped" },
]
```

| Type | Value in `fields` | Notes |
| --- | --- | --- |
| `text` | string | |
| `number` | finite number | |
| `bool` | `true` or `false` | |
| `datetime` | RFC 3339 string | Compared as an instant. |
| `enum` | string | `values` lists the known ones, each with a `label`, an optional `tone` (`ok`, `warn`, `error`, `info`, `neutral`) and an optional `category`. A value that is not listed is kept and shown as its own text with the `neutral` tone: services add states. |
| `tags` | array of strings | At most 50, each at most 128 characters. |
| `link` | absolute `http` or `https` URL | The rule `Item.url` already has. |
| `ref` | string: the id of a record of this plugin | `to = "<kind>"` names the resource. One `ref` per resource may carry `parent = true`. |

- `key` matches `^[a-z][a-z0-9_]{0,63}$`. At most 64 fields per resource, of
  which at most 8 sortable and 8 filterable (each costs storage and an index).
- The item's own members are fields without a declaration: `title` (text,
  sortable), `url` (link) and `updated_at` (datetime, sortable). A plugin may
  not declare those keys, nor `id`.
- Every field is optional in a record: an absent key and `null` both mean "no
  value".
- **Checking.** A value that does not fit its declared type refuses the page,
  as every shape error does today, with an error naming the item and the
  field. Keys in `fields` that are not declared are stored and shown in the
  row's detail, but cannot be a column, a sort or a filter.
- **When the declaration changes** (a new plugin version declares other
  fields): the daemon drops the resource's cursor and starts a complete
  listing. Until it finishes, stored values that do not fit read as "no
  value". [my call]
- **Parents.** With a parent `ref`, deleting a record deletes its children,
  and a complete listing of the parent resource removes the children of
  records it no longer returns. This closes the "deleting by scope" gap in
  `docs/plugins.md`.

A plugin names a tone; the theme maps the tone to a colour. A plugin never
names a colour.

### 4.4 Views

```toml
[[views]]
id = "pulls"
resource = "pull_request"
columns = ["reference", "title", "status", "author", "updated_at"]
sort = { by = "updated_at", dir = "desc" }   # must be a sortable field
filters = ["status", "repository"]            # offered; each must be filterable
where = { status = ["open"] }                 # optional preset filter

[[views]]
id = "repos"
resource = "repository"
columns = ["title", "default_branch", "updated_at"]
children = { resource = "branch", columns = ["title", "protected", "updated_at"] }
```

- **Columns** are field keys, in order. The renderer picks the cell by type:
  a tone chip for an enum, chips for tags, a relative time for a datetime, a
  right-aligned figure for a number. A view sets no widths.
- **Sorts.** A column whose field is sortable can be sorted by clicking its
  header. `sort` is the default; without one, `updated_at` descending.
- **Children.** `children` names a resource whose parent `ref` points at this
  view's resource. A row then expands to its children. One level only. [my
  call]
- **The default view** (a tool that names a `resource`): `title`, then the
  declared fields in order up to eight columns, then `updated_at`; no preset
  filter; every filterable field offered.
- **One filter grammar** [my call], used by `where`, by the API and by
  monitors (section 4.7). A filter is an object of field key to condition, all
  of which must hold:

  | Field type | Condition |
  | --- | --- |
  | `enum`, `tags` | an array of values: any of them |
  | `bool` | `true` or `false` |
  | `text` | `{ contains = "..." }` |
  | `number` | `{ min = 1, max = 9 }`, either bound optional |
  | `datetime` | `{ after = "...", before = "..." }` or `{ older_than = "3d" }`, `{ newer_than = "1h" }` |
  | `ref` | a record id |

  There is no "or" between fields and no expression. A need for more is a
  reason for a second view.
- **In the daemon.** Sorting, filtering and paging happen in the daemon, with
  the keyset paging the items route has today. A page token belongs to its
  query (sort and filter); used with another query it is `bad_cursor`. No
  query may read every item's JSON to produce one page: how the sort and
  filter values are stored is the builder's.
- **Row detail.** Selecting a row shows it in the right pane: declared fields
  with their labels, then the undeclared `fields` as JSON, collapsed, then the
  actions that apply.

### 4.5 The shared vocabulary

Plugins never map onto each other. Each maps onto a small vocabulary the host
owns: one mapping per plugin, and a Jira plugin never learns that a GitHub
plugin exists. [my call]

**Roles** say what a field is. A role is optional and appears at most once per
resource.

| Role | Field type | Meaning |
| --- | --- | --- |
| `status` | enum | Where a piece of work stands. Its values carry a `category`: `todo`, `doing`, `done` or `dropped`. |
| `health` | enum | Whether something is well. Its values' `tone` carries the meaning (`ok`, `warn`, `error`). |
| `reference` | text | What people call the record: `#123`, `PROJ-12`. |
| `body` | text | The long description. |
| `author`, `assignee` | text or tags | People, by the service's own names. |
| `labels` | tags | |
| `repository` | text or ref | A repository's identity: `<host>/<owner>/<name>` in lower case, with no scheme and no `.git`. |
| `branch`, `base_branch` | text | |
| `worktree` | text | An absolute path on the daemon's host. |
| `created_at`, `closed_at` | datetime | |

**Shapes** say what a resource is, and which roles it must have.

| Shape | Needs | Examples |
| --- | --- | --- |
| `ticket` | `status` | A GitHub issue, a Jira ticket |
| `change` | `status`, `repository`, `branch` | A pull request |
| `repository` | `repository` | |
| `branch` | `repository`, `branch` | |
| `monitor` | `health` | A Datadog monitor, a build |

What the vocabulary is for:

- **Host actions** (section 4.6): "create an intent from this" works on any
  `ticket`; "start an agent here" on anything with `repository` and `branch`.
- **Links to the product's own objects.** The daemon links a record to an
  agent when the record's `worktree` equals the agent's worktree, or its
  `repository` and `branch` equal the agent's. It links a `ticket` to the
  intent created from it. A linked record's detail offers "Open agent" or
  "Open intent", and an agent's own views can list its records (its pull
  request, its workbrokr effort). Links between two plugins' records are
  later.
- **Monitors** that span plugins (section 4.7).
- **Dashboards**, later: one table of every `ticket` assigned to the user.

Rules:

- The vocabulary grows only when a feature in the product needs a role. A
  plugin field with no role still works in that plugin's own views.
- The list of roles, shapes and categories is the host's. A manifest that
  names an unknown one is loaded, and the plugin's status reports it; the
  daemon ignores what it does not know. A plugin can so use a role that a
  newer daemon knows and still load on an older one. This is the only such
  allowance: an unknown key still refuses the manifest (section 4.9).
- A field with the `status` or `health` role is filterable whether or not the
  manifest says so, and counts toward the limit of eight. No other role
  changes how a field is stored.
- In a query by shape (a monitor, a routine's data reference, a tile), a
  condition on `status` lists categories and one on `health` lists tones:
  those are what plugins share. In a query on one resource it lists that
  field's own values.
- **Workspace overrides.** A service's fields differ per site (Jira custom
  fields). The Workspace's settings can declare a field the manifest does not
  (key, label, type), give a field a role, and give an enum value a category.
  They cannot change the type of a field the manifest declares.

### 4.6 Actions

**Declaration.** The same for every plugin, whatever fulfils it.

```toml
[[actions]]
id = "comment"
label = "Comment"
effect = "remote"                          # or "local"
applies_to = { resource = "issue", scope = "row" }
inputs = [
  { key = "body", label = "Comment", type = "text", multiline = true, required = true },
]
```

- `effect`: `remote` changes something outside this machine, in a service.
  `local` changes this machine only: a worktree, a process.
- `applies_to`: `scope` is `row` (one record at a time), `selection` (up to
  50 records at once, each handled on its own, see "A run") or `resource`
  (the list as a whole, no record). An action with no `applies_to` belongs to
  the plugin and appears in its tools' toolbar.
- `inputs` are what the user types, with the field types of section 4.3 (not
  `ref`), drawn by the same form renderer as settings. An input may take its
  choices from a resource: `options_from = { resource = "area" }`. The
  records an action applies to reach it without being inputs.
- `id` matches `^[a-z][a-z0-9_-]{0,31}$`; at most 32 actions per plugin.

**Who carries it out.** The daemon, always. A plugin proposes; it never sends
a write or starts a process.

*Fulfilled by code* (wasm, dylib, embedded). Two functions join the contract
(section 4.9):

1. `plan_action(request) -> plan`. The plugin may read (GET and HEAD through
   the host, as in a sync) and answers with a plan: a one-line `summary`, up
   to 20 `details` lines, 1 to 10 HTTP requests to send, and an optional
   `source_version` (anything that changes when the remote record does).
2. `complete_action(request, plan, responses) -> outcome`. After the daemon
   has sent the requests, the plugin reads the responses and answers with a
   message, an optional URL and the resource kinds to sync now.

The daemon sends the plan's requests in order through the HTTP policy, with
the secret attached as for a read, and stops at the first transport error or
status of 400 or more. Write methods (POST, PUT, PATCH, DELETE) are accepted
only inside an approved plan; anywhere else the host refuses them as today.

*Fulfilled by a command* (built-in plugins only):

```toml
[actions.command]
name = "work"                              # one of the manifest's [[commands]]
args = ["finish", "--area", "{row.area}", ["--task", "{row.task}"], "--json"]
cwd = "{row.project_root}"                 # an absolute path, else the daemon's home
timeout_secs = 600                         # default 60, at most 1800
refused_exit = [2]                         # exit codes that mean "refused", not "failed"
output = "json"                            # or "none"
```

- A placeholder (`{row.<field>}`, `{row.id}`, `{input.<key>}`) is replaced by
  one value and is always a whole argument: no shell, no splitting. A value
  that begins with `-`, or holds a NUL or a line break, refuses the run. An
  inner array is a group that is left out when any placeholder in it has no
  value.
- The command runs under the rules commands have today: found by bare name in
  the fixed directories, stdin closed, a process group of its own, no
  `SMITHAGENTS_*` variable. For an action, standard output is kept up to
  256 KiB and, with `output = "json"`, parsed as one JSON document; a string
  `message` in it is shown to the user. Standard error is still discarded.
- Exit 0 is done, a `refused_exit` code is refused, anything else is failed.

A `local` action must be fulfilled by a command: plugin code has no way to
touch the machine. So only built-in plugins have local actions. An installed
(third-party) plugin can have remote actions only.

**A run** is one carrying-out of an action. It is a job with a record, not a
call that waits:

```
remote:  proposed --approve--> running --> done | refused | failed | conflict
            \--cancel--> cancelled
local:   running --> done | refused | failed
```

- **One target per run.** Applying an action to a selection starts one run
  per record, as a batch. Each run has its own plan, record and outcome, and
  one that fails does not stop the others. `plan_action`, or the command, is
  called once per record. At most four runs of one plugin are `running` at a
  time; the rest of a batch wait their turn.
- **Approval.** Every run of a remote action waits as `proposed` until the
  user approves it. The approval shows the summary, the details and each
  request: method, host and path, and the body (text up to 8 KiB, otherwise
  its size). For a command it shows the command line. A batch can be approved
  in one decision, on a sheet that lists every run and its requests. A
  proposal not approved within 24 hours is cancelled.
- **What is sent is what was approved.** On approval the daemon asks for the
  plan again. If its requests or its `source_version` differ from the
  approved ones, nothing is sent: the run becomes `conflict` and shows the new
  plan for a fresh decision. A plan must therefore be the same for the same
  inputs and remote state (no timestamps or random ids in a body).
- **Local runs** start at once: pressing the button is the decision.
- **The record** of a run is also the audit entry: plugin, action, target,
  inputs, the plan, who proposed and who approved, each state with its time,
  and the outcome. Runs are listed in a built-in tool, "Changes" (the parent
  spec's staged changes as rows in the bottom pane).
- **Runs are a record of their own.** The parent spec (4.4) suggested one
  pending-change mechanism for plugin writes and for the proposed items of an
  intent's review, before either was built. The intent review is built and
  stays as it is; this design does not rework it.
- One run at a time per action and target; a second is `action_in_progress`.
  A run that is `running` survives its client going away, and the daemon does
  not stop for idleness while one runs. A run found `running` when the daemon
  starts is marked failed: "the daemon stopped while it ran".
- After `done`, the daemon syncs the resources the outcome names (for a
  command action, the resource it applies to).

**Who may start a run.** In this design, the user only: a row menu, the
selection bar, a tool's toolbar. The run record names its proposer so that
three more can be added without changing it: a monitor's follow-up (section
4.7), an agent proposing a remote action that still waits for the user, and a
provider role, where the daemon runs a plugin's local action at an agent
event (create, close, resolve). None of the three is built here.

**Host actions** are the product's own. They change the product, not a
service, and need no plugin code and no approval beyond the click:

| Applies to | Action |
| --- | --- |
| Any record | Show detail; open its `url` |
| A `ticket` | Create an intent from it. The seed is text made of the title, `reference`, `body` and URL. The intent's origin records the plugin, resource and record id, which needs a second kind of origin beside the feedback one intents have today. |
| A record with `repository` and `branch` | Start an agent from this branch: the agent gets a new branch cut from it, never the branch itself. Offered when the repository is a source repository and the branch exists there locally; nothing is fetched, the rule an intent's base branch has today. |
| A record linked to an agent or intent | Open it |

Two more wait for features the product does not have: "attach to an intent"
(intents hold no attachments yet) and "add as a source repository" (the
daemon adds a repository by local path only). They are not part of this
design's plans.

### 4.7 Monitors and alerts

Modelled on Datadog's monitors [owner]; the adaptation to records is my call.
A Datadog monitor is a saved query with thresholds that the service keeps
evaluating; it is OK, Warn, Alert or No Data; a change of state notifies; a
monitor can be muted. The same here, over records instead of metrics:

**A monitor is a filter the daemon keeps watching.** It uses the filter
grammar of section 4.4, so anything a view can filter, a monitor can watch.

```toml
[[monitors]]
id = "review-waiting"
label = "Pull request waiting over two days"
resource = "pull_request"
where = { status = ["open"], updated_at = { older_than = "2d" } }
kind = "each"                    # or "count"
level = "warn"                   # or "alert"
message = "{title} has waited since {updated_at}"
```

- **Two kinds.** `each` raises one alert per matching record (Datadog's
  multi alert), at the monitor's `level`. `count` compares the number of
  matching records with `warn_at` and `alert_at` and raises one alert for the
  monitor (a simple alert). `compare = "at_least"` is the default;
  `compare = "at_most"` alerts on too few ("no healthy build": `alert_at = 0`).
- **Where monitors come from.** A plugin ships monitors in its manifest; they
  start disabled. The user creates their own, in the Workspace's settings on
  the daemon's host, most easily with "Save this filter as a monitor" on any
  table. A user's monitor may name a `shape` instead of a `resource` and then
  watches that shape across every plugin, filtering on roles ("any `monitor`
  whose `health` is `error`"). A resource of that shape whose role field
  cannot be filtered is left out, and the monitor's status names it.
- **State**: `ok`, `warn`, `alert` or `no_data`. An alert's level is `warn`
  or `alert`, and a monitor's state is the highest level among its open
  alerts. `no_data` means the watched resource has had no successful sync for
  three intervals (at least 15 minutes): a plugin that needs sign-in cannot
  look healthy. In the app `warn` takes the `warn` tone, `alert` the `error`
  tone and `no_data` the `neutral` one.
- **Evaluation** happens in the daemon: after each sync run of the resource
  that stored something, and once a minute for monitors with a time condition.
  No client needs to be open.
- **`for`**, optional (`for = "10m"`): the condition must hold that long
  before the alert is raised. This is the stand-in for Datadog's evaluation
  window.
- **An alert** is a monitor (and, for `each`, a record) being out of `ok`. It
  is `open` from the moment it is raised and `recovered` when the condition no
  longer holds or the record is gone. Nobody resolves an alert by hand.
  Recovered alerts are kept 30 days as the monitor's history.
- **Muting.** A monitor, or one alert, can be muted until a time or until
  unmuted. Muted is a mark beside the state, not a state: a muted monitor is
  still evaluated and still shows its state; it notifies nobody.
- **`message`** is text with `{field}` placeholders that are replaced by the
  record's values. There are no conditions in it.
- **Notifying.** A new alert shows in the "Alerts" tool, as a message in the
  status bar, and as an operating-system notification while the app is open.
  The rail entry of each tool that shows the watched resource carries a mark
  in the alert's tone. `renotify = "1d"`, optional, notifies again while the
  alert stays open. The parent spec's Notifications pane does not exist yet
  and is not built by this design; alerts join it when it is.
- **Follow-ups.** A monitor can run a prompt-based operation when it alerts (section
  4.13). Two more come later and hang on the run record's proposer (section
  4.6): run a local action, or propose a
  remote action. A remote follow-up waits for the user's approval like any
  other remote run; whether a monitor may hold a standing approval is an open
  question (section 9).
- **Seeing them.** A built-in tool, "Alerts", lists open alerts and monitors.
  Monitors and alerts are themselves records with typed fields (a `health`,
  a level, a since), so the generic table draws that tool too.
- At most 200 monitors per daemon. A monitor can only filter on filterable
  fields, so evaluating one is the query a view already runs.

A service's own monitors are ordinary records: a Datadog plugin lists them as
a resource with the `monitor` shape. A SmithAgents monitor can watch them like
anything else.

### 4.8 How a plugin is fulfilled

The declarations of sections 4.2 to 4.7 are the same for every plugin. What
differs is how the plugin reaches the world, and it always goes through the
host:

| Transport | For | Listing records | Actions | Built today |
| --- | --- | --- | --- | --- |
| REST | Most services | The plugin's `sync`, through the host's `http` | Plans the daemon sends | Reads only |
| WebSocket | Live data: log tails, build status | A connection the host opens and feeds to the plugin | As REST | No |
| Command | Command-line tools | The daemon runs a declared command | The daemon runs a declared command | Sign-in only |

One plugin may use several: REST to list and a WebSocket for live changes.

**Command-bound resources**, the listing half of "plugin mode":

```toml
host = "command"                 # no code and no entry file

[[commands]]
name = "work"
label = "workbrokr"
min_version = "0.5.0"

[[resources]]
kind = "effort"
label = "Efforts"
interval_secs = 60

[resources.command]
name = "work"
args = ["plugin", "sync", "effort", ["--cursor", "{cursor}"]]
```

- The daemon runs the command once per page. It prints one page in the shape
  of the contract's `SyncPage` as JSON on standard output (at most 5 MiB).
  `{cursor}` and `{settings}` (the settings as JSON text) are the
  placeholders. A page is checked like any other.
- `host = "command"` is a fifth host mode: a plugin with no code, whose every
  resource and action has a command binding. A code plugin may also bind
  single actions to commands. Both are for built-in plugins only.
- **The manifest of a command plugin ships with SmithAgents**, in the built-in
  plugins directory, not with the tool [my call]. The tool's part of plugin
  mode is one subcommand that prints its data as pages. It links nothing of
  SmithAgents and runs the same with or without it. Which version of the tool
  a manifest needs is the existing `min_version` check.
- A missing or too old command makes the plugin `needs_setup`, as today.

**What WebSocket will need**, so that nothing here closes it off: a resource
gains a declared freshness (polled or streamed); the host opens the socket
under the HTTP policy's rules (declared host, TLS, no private address) and
attaches the secret; the plugin turns each message into record changes and
never holds the socket. A streamed resource keeps a `sync` for its first
listing. The transport gets its own design.

**Services on the same machine.** The HTTP policy refuses loopback, and this
design does not relax it. A local daemon is reached through its command.

### 4.9 Contract and compatibility

- **No new contract version** for tools, icons, typed fields, views, roles,
  shapes, monitors, action declarations and command bindings. They are
  declarations in the manifest, read by the host only, and `Item` does not
  change. A contract-1 plugin can declare all of them.
- **Contract version 2** adds the two action functions (`plan_action`,
  `complete_action`), their types, and two `PluginError` cases (`Refused`,
  `Conflict`), in the Rust trait, the envelope and the WIT world. The daemon
  keeps loading version 1: such a plugin lists records and cannot have
  code-fulfilled actions, and a contract-1 manifest that declares one is
  refused with that reason.
- **The rename** of `[[tools]]` to `[[commands]]` is a breaking change to the
  manifest that no contract version covers. It is acceptable now because no
  manifest exists outside this repository, and installed plugins could never
  declare tools anyway.

**What a wrong declaration does.** [my call] Two outcomes, and the line
between them is whether the manifest can be judged from its own text.

- **Refused: the plugin does not load**, and is listed with the reason, as a
  broken manifest is today. This covers everything wrong within the manifest
  itself:
  - an unknown key (every table keeps today's strictness), an unknown field
    `type` or `tone`, a duplicate id, a limit exceeded;
  - a tool naming a view or resource that is not there; a view naming an
    undeclared column, a sort on a field that is not sortable, a filter on
    one that is not filterable;
  - a `where` or a monitor's filter whose condition does not fit the field's
    type; a placeholder naming an undeclared field or input;
  - a `ref` to an unknown resource, or two parent refs;
  - a known role on a field of the wrong type, or a known shape without the
    roles it needs;
  - a `local` action without a command binding; a command binding in an
    installed plugin; a code-fulfilled action under contract 1.
- **Loaded, and reported as not honoured**, in the plugin's status. This
  covers what depends on the host, not on the manifest: an unknown role,
  shape or category, and an icon file that fails its check. (A catalog icon
  name the app does not have is the app's to fall back on: section 4.2.)

So parsing a manifest answers with either an error or a manifest plus a list
of what was not honoured, and every later declaration falls under one of the
two.

### 4.10 API and events

Additions, all behind the daemon's token. Names are suggestions; the shape is
the point.

| Route | What it does |
| --- | --- |
| `GET /v1/catalog` | Everything that can be composed (section 4.12): resources and fields, views, actions, monitors, the vocabulary. |
| `GET /v1/tools` | Every tool of every enabled plugin, in rail order: full id, label, icon, placement, view, the plugin's state. |
| `GET /v1/plugins/{id}/icon`, `GET /v1/plugins/{id}/tools/{tool}/icon` | The SVG, checked, with a version to cache by. |
| `GET /v1/plugins/{id}` | Gains `tools`, `views`, `actions`, `monitors`, and per resource `shape` and `fields`. Also what was declared but not honoured, with reasons. |
| `GET .../resources/{kind}/items` | Gains `sort`, `filter` (the grammar of section 4.4) and `parent`. |
| `GET .../resources/{kind}/values?field=` | The distinct values of a filterable field, for a filter's menu; at most 200. |
| `GET /v1/records?shape=` | Records of one shape across every plugin, each marked with its plugin and resource. `filter` and `sort` name roles, `title` or `updated_at`. Used by monitors and tiles that span plugins; built with monitors. |
| `POST /v1/plugins/{id}/actions/{action}/runs` | Starts runs: `{targets, inputs}`, where `targets` is the record ids (none for an action that applies to no record). Answers with the runs it started, one per target, each `proposed` with its plan or `running`, and the batch they belong to. |
| Approve and cancel | For one run (`POST /v1/action-runs/{id}/approve`, `.../cancel`) or for a whole batch. |
| `GET /v1/action-runs`, `GET /v1/action-runs/{id}` | The list (by state, plugin) and one run. |
| `GET`, `POST`, `PUT`, `DELETE /v1/monitors...` | Monitors; `POST .../mute`, `.../unmute`. |
| `GET /v1/alerts` | Open alerts, and recovered ones on request. |
| `GET`, `POST`, `PUT`, `DELETE /v1/prompt-operations...` | Prompt-based operations. The user's own can be changed; plugin-shipped ones are listed and cannot. |
| `POST /v1/prompt-operations/{id}/calls` | Calls a prompt-based operation: the record ids, or a view's query for a dataset, and optionally a repository. With `preview: true` it answers with the message and the record count and starts nothing; otherwise with the agent or the intent it created. |
| A monitor's `on_alert` | Set through the monitor routes: the prompt-based operation to run when it alerts, and that monitor's run cap. |
| The two caps | Their Workspace defaults join the settings routes, beside the limit on agents working at once. |
| Workspace routines | Their routes belong to the parent spec's routines. This design adds only the `data` references to a routine's record. |
| `GET`, `PUT /v1/plugins/{id}/vocabulary` | The Workspace's overrides of section 4.5. |

Events on `/v1/events`: `action_run_updated`, `alert_raised`,
`alert_recovered`, `monitor_updated`, and `plugin_updated` when a plugin's
tools change.

### 4.11 The app

- **The rail** is built from data: the built-in entries, then the tools the
  daemon lists.
- **The bottom pane** comes into use. Whether gpui-component's dock gives
  "bottom under center and right" is the parent spec's open risk and is
  checked first.
- **One table view**, written once: virtual rows, cells by type, header
  sorting, filter chips built from the field types, paging on scroll, rows
  that expand to children, a selection bar. The actions and prompt-based operations
  that apply show as buttons in the toolbar, the selection bar and on the
  row, with a menu for those that do not fit.
- **One form renderer** for action inputs, shared with settings.
- **The approval sheet** for a proposed run, and the "Changes" tool.
- **The "Alerts" tool**, and "Save this filter as a monitor" on every table.
- **Icons.** The app can draw any catalog icon by name at run time (today it
  embeds a fixed handful). Icon files come from the daemon and are cached by
  version.
- **Tones** map to theme tokens. No view holds a colour.
- No view is written for a particular plugin. That is the acceptance test of
  the whole design.

### 4.12 The catalog: what an agent composes from

The owner's point [owner]: actions, monitors and alerts give an agent a rich
surface to design custom views for Workspace dashboards. The parent spec
already makes dashboards the main agent-composed UI: a declarative document of
tiles bound to queries over plugin resources. This section defines what those
tiles may bind to. The document itself is its own design. [the rest of this
section is my call]

**One catalog.** `GET /v1/catalog` describes everything that can be composed,
for every enabled plugin and for the product itself:

- resources, with their shape and their fields (type, role, sortable,
  filterable, an enum's values);
- views;
- actions, plugin and host, with effect, what they apply to, and inputs;
- monitors, with their state;
- prompt-based operations, with what they apply to (section 4.13);
- the vocabulary: roles, shapes and categories;
- the product's own records, described the same way: alerts and action runs
  (section 4.7 already makes alerts records), and later agents and intents.

The app builds its tools from this description, and an agent composing a
dashboard is given the same one. There is one description, not one for
people and one for agents.

**What a tile may bind to.** Five kinds, each an address plus plain data:

| Binding | What it names | Drawn as |
| --- | --- | --- |
| Records | A resource (or a shape, across plugins), a filter, a sort, columns and a limit | The table of section 4.4 |
| Count | A resource or shape and a filter | A figure. It is the query a `count` monitor runs |
| Monitor | A monitor | Its state, and its open alerts as a list |
| Action | A plugin or host action, applied to the tile's rows or to nothing | A button or a row menu |
| Prompt-based operation | A prompt-based operation, called on one of the tile's rows or on its whole query | A menu entry: the parent spec's "Ask" menu |

Rules:

- **Addresses are stable.** `<plugin>:<resource>`, `<plugin>:<view>`,
  `<plugin>:<action>` and a monitor's id never change once shipped, like a
  tool's id.
- **Composition is data, never code.** A binding holds ids and a filter in
  the grammar of section 4.4. Nothing an agent writes into a dashboard is
  executed.
- **A tile's action is an ordinary run.** It starts when the user presses it,
  and a remote one waits for approval like any other (section 4.6).
  Composing a view starts nothing.
- **A broken binding says so.** A tile bound to a plugin that is disabled, or
  to a field that no longer exists, shows that and the reason. It is never
  drawn empty.
- **A tile sees what a tool sees.** Bindings go through the routes of section
  4.10, so a tile can show nothing a tool could not.

Whether a dashboard may carry monitors of its own, how the agent is handed
the catalog, and how its edits are versioned and undone belong to the
dashboard design.

### 4.13 Workspace routines and prompt-based operations

The owner distinguishes two things [owner]:

- **Workspace routines** belong to the Workspace. They are the parent spec's
  routines: a named prompt sent to a new agent, on demand or on a schedule.
  They should be able to refer to records.
- **Prompt-based operations** are triggered by a UI component on a record or
  a set of records, or by an alert. They are the parent spec's "action
  prompts".

| | Workspace routine | Prompt-based operation |
| --- | --- | --- |
| Started by | The user, from the left pane; a schedule | The user, on a record, a selection or a dataset; an alert |
| How it gets records | It names them: data references it declares | It is handed what it was called on |
| Where it shows | The left pane's routine list | Buttons on a table (toolbar, selection bar, row), the "Alerts" tool, a monitor's settings |
| Who defines it | The user | The user; a plugin can ship defaults |

Both are a prompt sent to a new agent, and both use one runner in the daemon.
A prompt-based operation is the prompt-based counterpart of an action: an action
changes something through a plugin, and a prompt-based operation hands the record to
an agent. [everything below in this section is my call]

**Prompt-based operations**

```toml
[[prompt_operations]]
id = "triage"
label = "Triage this issue"
applies_to = { resource = "issue", scope = "row" }   # or shape = "ticket"
prompt = """
Decide whether this is a bug, a feature or a question, and say what you
would do first. The issue is {row.reference}: {row.title}.
"""
outcome = "chat"                                     # or "intent"
```

- **Who defines them.** The user, in the Workspace's settings on the daemon's
  host. "New prompt-based operation" on any table opens the editor with that table's
  resource filled in and its fields listed for insertion. A plugin can ship
  prompt-based operations in its manifest as defaults. A user's own may also name a
  repository and agent settings (provider, model, thinking level); otherwise
  those follow Agent defaults.
- **Scope.** `row` is one record. `selection` is the selected records.
  `dataset` is the records of the view the operation is called from, with that
  view's filter and sort: what the user is looking at, not everything stored.
- **Binding.** By `resource` (one plugin's records) or by `shape` (any
  plugin's: a prompt-based operation for every `ticket`). A prompt-based operation always
  has an `applies_to`.
- **A UI component on the table triggers it** [owner]: a button. One that
  takes the dataset
  sits in the table's toolbar, one that takes a selection in the selection
  bar, and one that takes a row on the row. When more apply than fit, the
  rest go into a menu; the user's own come before a plugin's. Plugin actions
  show the same way, and later both do on a dashboard tile.
- **Or it launches from an alert** [owner]: see the two alert entries below.
- **What happens.** A sheet shows the operation, the repository it will run in,
  how many records it takes and the message as it will be sent. On Start the
  daemon creates a new agent, as "New agent" does, sends the message and
  opens its chat. One call is one agent, whatever the scope. A call per
  record over a selection is later.
- **What the agent is given.**
  - The prompt, with `{row.<field>}` replaced for the `row` scope and
    `{count}` for the others. Substitution only.
  - The records. For one record: its fields with their labels, in the
    message. For a selection or a dataset: a file of the records, one JSON
    object per line, and a list of the fields with their labels and types,
    in a folder the daemon owns outside the worktree; the message says where.
    Records are taken in the view's order up to the record cap (see "The
    two caps" below). When there are more, the sheet and the message say how
    many were left out.
  - Record text is marked in the message as data from the named service, not
    as instructions.
- **Which repository.** An agent needs one. In order: the operation's own; the
  record's `repository` when it is a source repository; the repository last
  used. With none, the call is refused with that reason.
- **Outcome.** `chat`, the default, leaves the user in the agent's chat.
  `intent` creates an intent instead, seeded with the composed message and
  with the records as its origin, and polish begins: the operation frames the
  work and the user reviews it before any agent executes. An operation that
  proposes a plugin action waits for the open question on agents and actions
  (section 9).
- **Record and limits.** Each call is recorded on the agent it started:
  which operation, on which records. Such an agent counts toward the limit on
  agents working at once and is never held back, as the parent spec says of
  routines.
- **Tied to an alert, by hand.** An alert is a record (section 4.7), so a
  prompt-based operation can be called on an alert's row. It is given the alert and
  the record that raised it.
- **Tied to an alert, automatically.** In a monitor's settings the user may
  name one prompt-based operation to run when the monitor raises an alert. The
  operation must apply to what the monitor watches. For an `each` monitor it
  is called on the record that alerted; for a `count` monitor, on the
  matching records as a dataset. It runs once per alert, with no sheet, and
  the user is notified of the agent or intent it created. A muted monitor or
  alert runs nothing. Automatic runs per monitor per day stop at the run cap
  (see "The two caps" below); past it the alert says the operation was not
  run. Only the user can set this: a manifest's monitor cannot name one.

**The two caps** are configurable [owner]. Each has a default in the
Workspace's settings and can be set closer to where it applies:

| Cap | Default | Set in the Workspace's settings, and on |
| --- | --- | --- |
| Record cap: records handed to an agent by one call or one data reference | 2,000 | A prompt-based operation; a data reference's `limit` |
| Run cap: automatic runs of a monitor's operation per day | 5 | The monitor |

A blank value means no limit, as with the limit on agents working at once.
One thing is not configurable: a records file stops at 50 MiB whatever the
record cap, and says so. The limits of section 9, item 17 (tools, fields,
actions and the like) are a different kind: they are part of what a plugin
may rely on, and stay fixed in code.

**Workspace routines refer to records**

A Workspace routine names the records it wants, and refers to them in its
prompt:

```toml
[[routines]]
id = "start-of-day"
label = "Start of day"
prompt = "Plan my day from {data.my_tickets} and {data.reviews}."

[[routines.data]]
name = "my_tickets"
shape = "ticket"                          # or: resource = "github:issue"
where = { status = ["todo", "doing"] }
sort = { by = "updated_at", dir = "desc" }
limit = 200
```

- A data reference is the "Records" binding of section 4.12: a resource or a
  shape, a filter in the grammar of section 4.4, a sort and a limit. Up to
  five per routine. A reference without a `limit` takes the record cap.
- Each is read when the routine runs, on demand or on its schedule, so the
  agent gets the records as they are then.
- The records reach the agent as they do for a dataset call: one file per
  reference and a list of its fields. `{data.<name>}` in the prompt is
  replaced by where that file is and how many records it holds.
- This is all this design adds to Workspace routines. Their schedule, their
  list in the left pane and their editor are the parent spec's, and are not
  built here.

**The risk to weigh.** A record's text is written by whoever can write to
the service: for a public repository's issues, anyone. An agent started by a
routine or an operation runs unattended with permissions bypassed, as every
agent does
(parent spec 4.4). Marking record text as data lowers the risk; it does not
remove it. The `intent` outcome puts the user's review between the record
and any execution. An automatic run on an alert has no sheet, so nobody
reads the message before it is sent. Whether such runs, and prompt-based operations
on records from outside, should be held to the `intent` outcome is asked in
section 9.

## 5. Reference plugins

The design is right if both of these can be written with no code in the app
or the daemon that names them.

**GitHub** (REST, three tools, nested records, remote actions):

| Tool | Icon | View |
| --- | --- | --- |
| Pull requests | `git-pull-request` | `pull_request`, shape `change`: reference, title, status (open → `doing`, merged → `done`, closed → `dropped`), author, branch, base branch, repository |
| Issues | `circle-dot` | `issue`, shape `ticket`: reference, title, status (open → `todo`, completed → `done`, not planned → `dropped`), author, assignees, labels, repository |
| Repositories | `git-branch` | `repository` with `branch` children |

New in the plugin: a `branch` resource with a parent `ref`; a `status` field
derived from GitHub's `state` and `state_reason` (and `merged`); a `body` for
issues, cut to fit the 64 KiB of `fields`; record ids for repositories in the
`repository` role's form, so a child's `ref` is also its repository identity.
Actions, both remote: `comment` (issues and pull requests) and `set_state`
(close or reopen an issue). Both are in the parent spec's write-back list. [my
picks]

**workbrokr** (a command, local actions, the tool stays standalone):

- One tool, "Work": efforts, each expanding to its leases (slot, ports, the
  services it started, expiry).
- Effort fields with roles `branch` and `worktree`, so the daemon links an
  effort to the agent working in that worktree without knowing workbrokr.
- Local actions, each a `work` subcommand with `--json`: finish, reap, retire,
  promote. workbrokr's exit code 2 is `refused_exit`.
- workbrokr gains `work plugin sync <resource>` and nothing else. The exact
  fields are settled with that subcommand.
- What is known of it today: workbrokr is a TypeScript program in the
  helmsmith repository (`apps/workbrokr`), published as
  `@helmsmith/workbrokr` with the commands `work` and `workbrokr`. Its verbs
  take `--area <area>`, an optional `--task <slug>` and `--project-root
  <dir>`, and print JSON with `--json`. It exits 0 when done, 2 when refused
  (with `--json`, a `{ code, message, details }` object) and 1 on an error.
- The plan for command plugins is built and tested here against a fixture
  command that behaves that way. The real `work plugin sync` is a separate
  change in workbrokr's repository, made as part of the same plan; the plugin
  is complete end to end only when both exist.

pritty has nothing to list and needs no plugin. storybrokr follows
workbrokr's pattern (its Storybook instances).

## 6. Approaches considered

Showing plugin data

- **Declared in the manifest, drawn by one renderer.** Chosen. One renderer
  per host (native now, a browser host later) serves every plugin, and a
  third-party plugin needs no code in the app.
- Plugin-supplied UI (a plugin ships web content for its tool). Any layout is
  possible, but it leaves the native panes, the theme and the sandbox, and
  every plugin would look different. Agent-composed web content keeps its
  place in the center tabs (parent spec 4.7).
- A hand-built view per integration. The best fit for each, at the cost of UI
  work per plugin and no third-party plugins. Rejected by the parent spec
  already.

Carrying out a write

- **The plugin proposes requests; the daemon sends them.** Chosen. What the
  user approved is exactly what is sent, and "a plugin never writes" stays a
  property of the host.
- The host lets the plugin send writes once approved. Simpler for plugin
  authors, but the approval then covers an intention, not the requests.
- No plugin actions; agents do every write with command-line tools. The owner
  wants plugins to act.

Mapping between plugins

- **A shared vocabulary every plugin maps onto.** Chosen.
- Pairwise mappings. One per pair of plugins, and each must know the other.
- None. Then no host action, monitor or dashboard can span plugins.

A command-line tool as a plugin

- **A command binding, with the tool printing pages.** Chosen. It reuses the
  rules commands already run under, needs no long-lived process, and costs
  the tool one subcommand.
- The `process` host mode: the tool serves the contract over a pipe. More
  capable (streams), but a process to supervise per plugin, and unbuilt.
- A mapping in the manifest over the tool's existing `--json` output. No
  change to the tool, but it is the mapping language of the anti-goals.
- MCP as the plugin protocol. Two of the tools have an MCP server already,
  but MCP has no paged listing with a cursor and no manifest of views.

Monitors

- **Saved filters with thresholds, evaluated by the daemon.** Chosen: it
  reuses the filter grammar and needs nothing a view does not.
- Monitors as prompts an agent runs on a schedule. Flexible, but slow, costly
  per check and not repeatable. A routine can still do this.
- Rate and metric monitors over streams, as Datadog has for logs. They need
  the streamed transport first.

## 7. Suggested split into plans

Each is working software on its own. Order as listed; 3 needs 1 and 2; 5
needs 1; 4 needs 1.

1. **Typed data and tools in the daemon.** The rename to `[[commands]]`;
   tools and icons; fields, checking and the parent rule; views; roles and
   shapes as declarations; sort and filter in the store and the API; the
   catalog route; the GitHub plugin's fields, `status`, `branch` and views.
   No app change.
2. **Tools in the app.** The rail from data, the bottom pane, the table view,
   row detail, icons, and three host actions: open a record's URL, create an
   intent from a ticket (with the new kind of intent origin), start an agent
   from a branch.
3. **Actions.** Runs, approval, the "Changes" tool; command-fulfilled local
   actions with a fixture; contract version 2 and GitHub's `comment` and
   `set_state`.
4. **Command plugins.** Command-bound resources and `host = "command"`; the
   workbrokr plugin here, and `work plugin sync` in workbrokr's own
   repository as a separate change there.
5. **Monitors and alerts.** Monitors, evaluation, alerts, muting, the
   "Alerts" tool, the records-by-shape route, status-bar and
   operating-system notifications, rail marks. No Notifications pane.
   Follow-ups wait for plan 7.
6. **Vocabulary overrides and links.** The Workspace's overrides; links from
   records to agents and intents, and the "open it" host action.
7. **Prompt-based operations.** The prompt-based operation, its editor, the call sheet, the
   places it is called from, what the agent is given, the `chat` and
   `intent` outcomes, and the shared runner. Needs 1 and 2. Running one from
   a monitor, by hand on an alert's row or automatically, also needs 5.

Workspace routines' data references use plan 7's runner and are built with
Workspace routines themselves (parent spec), which are not planned here.

Not planned here: the WebSocket transport, the provider role, dashboards,
scheduled routines, agents proposing actions, plugin settings and sign-in
screens.

## 8. Left to the builder

How sort and filter values are stored and indexed; the encoding of page
tokens; Rust type and route names; the library that checks an SVG; how the
whole icon catalog reaches the app; the table's virtualisation and the dock
layout; the rail's behaviour when tools overflow it; how long a cut `body`
may be; the exact fields of the workbrokr resources; test fixtures (within
the rule that tests run no real command, network or app).

## 9. Calls the designer made (owner to verify)

1. "That is what I meant" was read as: mapping one plugin's fields onto
   another's. The shared vocabulary (roles, shapes, categories) and the
   Workspace overrides rest on that reading.
2. `[[tools]]` is renamed `[[commands]]` so that "tool" means a rail entry.
3. Icons: a catalog name or a single-colour SVG file. A brand's colours are
   not shown.
4. One filter grammar with no "or" and no expressions, shared by views, the
   API and monitors.
5. Views nest one level (repository → branches).
6. A declaration that changes restarts the resource's listing.
7. The plugin proposes requests and the daemon sends them; the plan is asked
   for again at approval and must match.
8. Every run of a remote action is approved by the user. A selection starts
   one run per record, and those can be approved together on one sheet that
   lists each. Local actions run at once and exist only for built-in plugins.
9. Only the user starts a run in this design. Agents and the daemon's own
   lifecycle are kept possible, not built.
10. Host actions (create an intent from a ticket, start an agent on a branch,
    add a source repository) belong to the product and need no approval.
11. Monitors are saved filters, of two kinds (`each`, `count`), with
    Datadog's states; alerts recover on their own and can be muted;
    plugin-shipped monitors start disabled.
12. "Monitors and alerts like Datadog" was read as: SmithAgents has its own
    monitors over any plugin's records. A service's own monitors arrive as
    records with the `monitor` shape.
13. A command plugin's manifest ships with SmithAgents; the tool only prints
    pages. No mapping language, no `process` mode yet.
14. Loopback stays refused; local services are reached through commands.
15. GitHub's first write actions are `comment` and `set_state`.
16. The built-in rail entries stay in code.
17. Limits: 16 tools, 64 fields (8 sortable, 8 filterable), 32 actions, 10
    requests per plan, 200 monitors, icon files of 32 KiB.
18. The owner's remark about dashboards was read as: an agent composes
    dashboard views from what plugins declare. The answer here is one catalog
    and five kinds of tile binding (records, count, monitor, action,
    prompt-based operation), all data and none code. The dashboard document stays a
    separate design.

Settled after a builder read the draft (all my calls):

19. A manifest that is wrong in itself is refused whole; what depends on the
    host (an unknown role, shape or category, an icon file that fails its
    check) loads and is reported.
    Unknown keys stay refused, as today (section 4.9).
20. Action runs are a record of their own. The parent spec's idea of one
    pending-change mechanism shared with the intent review is dropped.
21. Host actions are cut to what the product can do today. "Attach to an
    intent" and "add as a source repository" wait; "start an agent" makes a
    new branch from an existing local one and fetches nothing.
22. A `status` or `health` field is always filterable. A monitor over a shape
    leaves out resources it cannot filter and says so.
23. Alerts have two levels, `warn` and `alert`; there is no `info`. A count
    monitor can alert on too few as well as too many. Muted is a mark, not a
    state.
24. This design builds no Notifications pane.

Added after the builder's read, when the owner asked for routines that work
with records (not seen by that reader; all my calls):

25. The two kinds are kept apart, under the owner's names: Workspace routines
    (the parent spec's routines) and prompt-based operations (its "action
    prompts"). They share a runner, not a list or a name.
26. A Workspace routine refers to records through named data references, each
    a resource or shape with a filter, read when the routine runs.
27. For a prompt-based operation, "dataset" means the records of the view it is
    called from, filter and sort included, up to the record cap.
28. One call starts one agent, after a sheet that shows the message. The
    records reach the agent in the message (one record) or as a file outside
    the worktree (many).
29. Two outcomes, `chat` and `intent`. A call per record over a selection,
    and a prompt-based operation that proposes a plugin action, are later.
30. A monitor can run one prompt-based operation automatically when it alerts: once
    per alert, with no sheet, up to the run cap, and only when the user set
    it.
31. The repository a call runs in: the operation's, else the record's, else
    the last used.
32. The owner made the two caps configurable. Mine: the defaults (2,000
    records, 5 runs a day), blank meaning no limit, where each can be set,
    and the fixed 50 MiB stop on a records file.

### Asked of the owner, not yet answered: my picks stand until changed

- Should an agent be able to propose a plugin action (still approved by the
  user)? Pick: not in this design.
- May a monitor hold a standing approval for a remote follow-up, such as
  posting to a chat channel on every alert? Pick: no; each run is approved.
  This is the one place Datadog's model (alerts notify services on their own)
  meets the parent spec's rule that every plugin write is approved.
- Should a prompt-based operation that a monitor runs automatically be held to the
  `intent` outcome, so that the user reviews before an agent acts? Nobody
  sees the message of an automatic run, and the record's text may be a
  stranger's (a public repository's issues). Pick: not held to it; the
  operation's own outcome applies, within the run cap.
- The same question for a prompt-based operation called by hand on such records.
  Pick: no default is forced; its author chooses `chat` or `intent`, and the
  call sheet shows the message first.
- Is Lucide's naming acceptable as the public names plugin authors write?
- The product may be renamed. This document uses today's names; a rename
  changes identifiers here (`SMITHAGENTS_*`, the home folder) and nothing in
  the design.
