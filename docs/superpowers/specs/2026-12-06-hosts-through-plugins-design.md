# Hosts through plugins: pull requests, issues, a clone from a provider (Design)

Status: approved by the coordinator in the owner's place, 2026-12-06 (decision
170), for the owner to verify; written and revised the same day for the
coordinator's rule that each provider's work lives in its plugin. Pre-flighted
2026-12-06 (`a3-preflight.md`: BLOCKS 0, WRONG 7, SMALL 22, S18 to S22 in its
addendum; its second pass WRONG 1, SMALL 5); the rulings are in decision 168
and are applied here, each marked **[ruling W<n>]** or **[ruling S<n>]**.
Roadmap part A3 of "Roadmap after folder mode (2026-11-28)" in
`2026-11-23-smithagents-architecture-design.md`: "hosts through plugins: pull
requests, issues, clone from a provider, built as plugin actions; needs A2 and
D3", and its line "A3 is built on D3". Written against `main` at `0c7962c`, read
only; B4 (`feat/agent-isolation`, not merged) read from its design and its plan 2.

Legend: **[owner's words]** = the owner's own words. **[rule]** = the
coordinator's binding rule of 2026-12-06, raised by the owner ("plugins are
developed and built isolated"). **[ruling …]** = the coordinator's ruling on the
pre-flight (decision 168). **[built]** = as the code on `main` has it. **[my
call]** = decided here, with its reason; every one is listed again under "Calls
made for the owner (to verify)" with what it costs if wrong.

## Intent and why

The owner's words for the container strategy: "should assume source control
since i assume a PR to deliver changes" [owner's words, 2026-11-29; decision
74]. The architecture design adds: "Git is built into the daemon; a host (GitHub
first) is a plugin that supplies sign-in, pull requests and issues, so another
host needs only a plugin." And the plugin design (section 4.6) gives the way a
plugin changes anything in a service: an action, planned by the plugin, approved
by the owner exactly as shown, sent by the daemon.

What is built stops short of that:

- The GitHub plugin lists repositories, branches, issues and pull requests and
  has two actions, `comment` and `set_state` [built: `plugins/github/plugin.toml`,
  `plugins/github/src/actions.rs`]. Nothing can open a pull request or an issue.
- Nothing in the product knows which plugin hosts a repository. The daemon reads
  a repository's `origin` only to match a record to it [built:
  `crates/server/src/repo_identity.rs`, `GET /v1/repos/match`].
- A repository is added by a path on the runtime's machine, as a folder, an
  existing git repository or a new one [built: `AddSourceControl` in
  `crates/core/src/agent.rs`]. A hosted repository has to be cloned by hand
  first.
- A worktree agent is told to "open the pull request when you are done" [built:
  `crates/server/src/brief.rs`], with whatever its environment holds. A
  container agent (B4) has no credential: it commits, the owner presses
  Deliver, and the daemon pushes its branch. B4 leaves the pull request to this
  part: "Opening the pull request is a plugin action (hosts through plugins, A3;
  not designed)" and, until then, "the owner opens the pull request from the
  compare page".

This part makes a host a role a plugin fills, so that a pushed branch becomes a
pull request through the owner's approval of the exact request, an issue can be
opened from the app, and a hosted repository can be cloned with the host's
sign-in. GitHub is the first host, and all of GitHub's part is in its plugin.

## The rule: a provider's work lives in its plugin [rule]

Each provider's work lives in its plugin and is built there. GitHub's pull
requests, issues and clone are the GitHub plugin's (`plugins/github`, built
sandboxed as `plugins/github-wasm`), declared as actions through D3's contract,
as `comment` and `set_state` are; another provider is another plugin, never code
in the daemon. The daemon and the app get only generic host pieces that work for
any plugin through the shared vocabulary (roles, shapes, host actions), and
never name GitHub. A piece that seems to need provider-specific code in the
daemon is written below as a call for the owner, with its cost, never as the
design's choice.

**The clone is the one place this design reads the rule narrowly** (call 18,
which stands). A D3 action cannot write a folder on the runtime or add a source
repository, so the clone's provider part, what the GitHub plugin owns, is the
repository's clone address (a record field with a role) and the declaration of
which secret git may use; the clone itself and the new repository are a
generic host action of the daemon (H5, H6).

**What lives in the GitHub plugin** (every line touches only `plugins/`):

| Piece | Where |
| --- | --- |
| The action `open_pull_request`: its plan (reads the branches and the open pull requests), its request, its outcome, `Closes #n` in the body | `plugins/github/plugin.toml`, `plugins/github/src/actions.rs` |
| The action `create_issue` | the same |
| A repository record's clone address (GitHub's `clone_url`), as a field with the role `clone_url` | `plugin.toml`, `plugins/github/src/repos.rs` |
| The declaration `[provides.host]`: `github.com`, which secret git may use and as which user (`x-access-token`, GitHub's convention), which action opens a pull request, the compare page's address | `plugin.toml` |
| GitHub's own words in plans, outcomes and refusals | `plugins/github/src/actions.rs` |
| Their tests | `plugins/github/tests/{actions,repos,manifest}.rs` against `Scripted`; the plugin host's contract tests (`crates/plugin-host/tests/wasm.rs`) as they stand |

**The generic host pieces, and why each cannot live in a plugin:**

| | Piece | Where | Why it is not in a plugin |
| --- | --- | --- | --- |
| H1 | The `[provides.host]` table, its checks, the status's `host` category, and which plugin holds each host | `crates/plugin-protocol/src/manifest.rs`, `crates/server/src/plugins/hosts.rs` (new), `plugins/manager/status.rs` | The manifest's reader is the host's; a plugin fills the table, and the daemon must read it before any plugin code runs, to know which plugin serves a repository |
| H2 | The role `clone_url` in the shared vocabulary | `crates/plugin-protocol/src/vocabulary.rs` | The vocabulary is the host's by its own rule ("The vocabulary the host owns. Plugins never map onto each other") |
| H3 | A repository's host: `host_of` and `GET /v1/repos/hosts` | `crates/server/src/hosts.rs` (new), `api/` | The repository's folder and its `origin` are on the runtime's disk and are the daemon's; a plugin has no file system (wasm) and is never given a repository |
| H4 | An agent's pull request: the draft and the start | `crates/server/src/hosts.rs`, `api/` | The agent, its branch, its intent and its delivery are the daemon's; a plugin is given a record, inputs and settings, never an agent. What it starts is the plugin's own action, through D3's `start_runs` |
| H5 | The clone (init first, then the fetch) into a folder, then a source repository | `crates/server/src/git/clone.rs` (new), `repo_coord.rs` | It needs git and the runtime's disk, and makes a repository row, which is the daemon's; a wasm plugin has no file system, an installed plugin's commands never run, and a D3 outcome cannot add a repository |
| H6 | Handing a host's git credential to git: the helper, scoped to the host, the value by name | `crates/server/src/git/credential.rs` (new), shared with B4 | A wasm plugin never holds it (the host attaches it to requests), and git and the repository are the daemon's; the value is resolved by A1's secrets service in the daemon [ruling S18] |
| H7 | The meeting with Deliver: the credential when `[container_git]` has none, the compare link | B4's delivery code, `secrets/agent_env.rs` | Deliver is the daemon's (B4) |
| H8 | The sign-in check before a pull request | reads A2's rows | The sign-in service is A2's |
| H9 | The app: the host line on a repository, the clone choice, `Clone to <runtime>…` on any record of shape `repository`, an agent's `Open pull request…` and its form, "Also given to git for …" | `crates/app/` | The app draws by shapes, roles and the daemon's answers |

None of H1 to H9 names a provider; their tests use a made-up host plugin for
`git.example.com`, never GitHub.

**Provider-specific code in the daemon today, or that seemed needed** (each a
call, below):

- Feedback's own `gh` calls (`crates/server/src/feedback/github.rs`): built
  before this rule; this part leaves them (call 21).
- B4's `compare_url`, which builds an address for `github.com` in the daemon (B4,
  not merged): this part moves it into the role as a declared address (call 20).
- The worktree agent's brief, which says "a GitHub remote is not required": a
  sentence, unchanged here (call 22).
- A clone's address made from an identity (`https://<identity>.git`) would be a
  guess about every host's layout: the address comes from the plugin's record
  instead (call 18).

## Goals

- A plugin can declare that it is a **host**: which git hosts it serves, which
  of its secrets git may use there, which of its actions opens a pull request,
  and where its compare page is. The declaration is what it is; the binding (the
  action, fulfilled by the plugin's code or by a command) is how [owner's words:
  "a command is one binding among several"].
- Each repository with source control has a **host**, read from its remote: its
  identity there (`github.com/octo/alpha`) and the plugin that serves it, or why
  none does. The app shows it on the repository's row (B3's D15: "A3 gives a
  repository a host and a name there").
- From an agent whose branch is on the host (a container agent's delivered
  branch, or a worktree agent's branch it pushed), the owner opens a **pull
  request**: a form filled in for them, then D3's approval sheet showing the
  exact request, then the daemon sends it.
- An **issue** can be opened from the Issues tool, and a pull request made for an
  intent that came from an issue closes that issue when it merges.
- A hosted repository can be **cloned** into a folder of the runtime's machine
  and added as a source repository, from a repository's record or from Settings,
  with the host's sign-in when it has one and with no credential left anywhere.
- GitHub's part of all of this is in its plugin, built and tested there [rule].
- The meeting places with B4 (the pushed branch, the push credential), A2 (the
  sign-in), B3 (each runtime's own plugins) and D6 (links) are each said once.
- All of it is tested with no real host, no real sign-in and no network beyond
  loopback.

## Non-goals

- **Pushing.** This part opens pull requests from branches that are already on
  the host. A container agent's branch gets there by B4's Deliver; a worktree
  agent's by its own push or the owner's. The daemon pushing a worktree agent's
  branch is not built here (call 4).
- Moving Feedback's own `gh` calls (its issues, an idea's draft pull request)
  behind the host role: a later item of its own on the fix list (call 21).
- Merging, reviewing, approving, requesting reviewers on or labelling a pull
  request; a pull request from a fork or into another repository; a new
  repository made on the host; GitHub Enterprise and any API host but
  `api.github.com`; webhooks.
- Cloning over SSH or to a host with a port, a shallow clone, submodules.
- An agent proposing a pull request (the plugin design's open question; its pick
  stands: not in this design), and a pull request opened without the owner's
  press.
- Grouping "the same repository on several runtimes" in the app: the data is
  here (the identity on each row); the view is B3's later work.
- Changing the worktree agent's brief.

## Anti-goals

- A pull request or an issue opened without the owner's approval of exactly the
  plan shown.
- A credential in a URL, an argument, a repository's `.git/config`, the owner's
  credential store, the database, a log, an answer, an event or an error. A
  sign-in is a pointer [A2]; the daemon persists no credential [rules].
- A host's git credential given to any host its role does not name, also
  through an `insteadOf` of the owner's git configuration or a redirect.
- A hook of the owner's configuration, or of the hosted repository, running
  while a credential is in git's environment [ruling W1].
- Hosted content written into the daemon's home [ruling W2].
- A folder that a stored repository names removed by a clone's take-back
  [ruling W7].
- New code in the daemon or the app that names a provider (`github`, `gh`,
  `github.com`) [rule].
- An installed plugin switching a built-in host plugin off by naming its host
  [ruling W3].
- A second way for an existing flow: Feedback's Submit and "Open pull request"
  of an idea intent behave exactly as today.

## Constraints (from what is built)

- **Actions** [built: `crates/core/src/action.rs`,
  `crates/server/src/plugins/manager/actions.rs` and `actions/plan.rs`]. A run is
  started by `PluginManager::start_runs(plugin, action, StartRunsRequest)`, which
  plans before it answers. A `row` action takes exactly one target, which must
  be a stored record of the named resource (`record_not_found` otherwise); an
  `options_from` input must name a stored record. An open run (proposed,
  approved or sending) holds the claim `(plugin, action, resource, record)`, so
  a second start on the same record is `action_in_progress`; an action of scope
  `resource` claims `(plugin, action, resource, none)`, one at a time for that
  action and resource [ruling S2]. `Actor` has one value, `User`. A remote run
  waits for an approval that names its `plan_digest`; on approval the plugin
  plans again and nothing is sent unless the requests and the `source_version`
  are the same (`actions/carry.rs`, `sends_the_same`). A proposal is cancelled
  after 24 hours.
- **The app approves only what it can show as sent** [decision 118]: a plan whose
  shown text is not what is sent (a hidden character, U+200B to U+200F and
  U+FE00 to U+FE0F among them, `crates/plugin-sdk/src/text.rs` `hidden`) has no
  Approve in the app. So a draft the daemon writes must hold no hidden
  character, an owner's edit that adds one must be refused before the sheet
  [ruling S4], and Feedback's mention guard (a zero-width space after `@`,
  `feedback/issue.rs`) cannot be reused in a plan.
- **The GitHub plugin** [built]: contract 2, `host = "wasm"`, `hosts =
  ["api.github.com"]`, one secret `token` (`gh auth token` when nothing else
  provides one), a required `repositories` setting (`owner/name`, at most 50).
  A repository record's id, and its `repository` role value, is its identity
  `github.com/<owner>/<name>` in lower case (`plugins/github/src/lib.rs`
  `identity`); an issue's and a pull request's id is `<repository id>#<number>`.
  Its plans read through the host and write nothing; `http::get` turns a 404
  into `PluginError::Settings` (`plugins/github/src/http.rs`); its `complete`
  reads only a `message` and an `html_url`, kept only on `github.com`
  (`link()`).
- **The store** [built: `crates/server/src/store/plugins.rs`] reads a record by
  id (`get_item`) and lists records filtered only by filterable fields; there is
  no lookup by a role value [ruling W5].
- **The contract** is 3 in this build (`CONTRACT_VERSION`); 3 added batch
  requests and other HTTP forms that this part does not need. A declaration in
  the manifest needs no new version.
- **Roles and the vocabulary** [built: `crates/plugin-protocol/src/manifest.rs`
  `Provides`, `vocabulary.rs`]: `[provides.secrets]` and `[provides.agent]`;
  A1's design reserved the same home for "the host role of A3". The status's
  `provides` lists `context`, `agent`, `secrets`, and `not_honoured` says what
  loaded but is not honoured. `Manifest::parse`, which discovery uses, makes an
  unknown key under `[provides]` a `ManifestNote::UnknownField` and an unknown
  field role a note; only `parse_strict` refuses either [ruling S1].
- **Claims decided once** [built: `crates/server/src/plugins/agents.rs`]: agent
  providers are decided when the plugin manager starts, in load order, whatever
  each plugin's enabled state; the first plugin keeps a claim, a later one is
  not honoured with a sentence in its `not_honoured` [ruling W3]. The load order
  is the embedded plugins, then every discovered plugin, built-in and installed
  together, by id (`discovery.rs` `discover`, `embedded.rs` `embedded_first`);
  for agents that is "built-ins by id" only because an installed agent provider
  is refused.
- **A repository's identity** [built: `repo_identity.rs`]: `remote_identity`
  makes `<host>/<path>` in lower case from `origin`'s push URL or URL (https,
  ssh and scp-like forms; the scheme, a user, a password, a port, a trailing `/`
  and one `.git` dropped); `None` for a local path, a `file:` URL or a path
  holding `@`. Reads are bounded: 8 at once, 5 s each, 15 s for one request. D6
  plan 1's Decision 17 compares repositories by this one rule, whole-string.
- **Adding a repository** [built: `repo_coord.rs`]: `add_repo` holds
  `repos_lock` for its whole length; `NewGit` takes a folder that is missing or
  empty (`folder_not_empty` otherwise). `refuse_overlap` refuses a git choice
  only for the same path as a stored repository (`repo_exists`) or a folder
  inside or around a plain one (`repo_overlaps`): git repositories may nest. It
  refuses the daemon's home only for a plain folder [ruling W2].
- **The daemon's home** [built: `crates/server/src/paths.rs`]: the installed
  plugins (`Paths::plugins_dir`, read at the next start), the worktrees
  (`worktrees_dir`) and the caches are folders under it.
- **git as the daemon runs it** [built: `git/exec.rs`, `git/worktree.rs`;
  ruling W1 corrects this paragraph]. `git_command` passes the daemon's whole
  environment, less the plugin secrets and `GIT_DIR`, `GIT_WORK_TREE` and
  `GIT_INDEX_FILE`. `isolated_command_with` adds `ISOLATED_CONFIG`
  (`core.hooksPath=/dev/null`, `core.fsmonitor=false` and others), every
  event's hooks switched off by `configured_hooks_off`, the hooks of a
  `HooksOff` switched off by name, `GIT_ASKPASS=""`, `GCM_INTERACTIVE=never`,
  and removes `UNWANTED_ENV` and every inherited `GIT_CONFIG_*`. Git 2.54
  (Apple's `/usr/bin/git`) runs hooks defined in configuration and has no switch
  per event, only one per name. For someone else's content the daemon has the
  untrusted fill (`fill_untrusted`): it reads the hook names the configuration
  defines inside the new folder, refuses (`NotSafe`) a name an argument cannot
  hold, a configuration it cannot read, or an event for which
  `no_hook_would_run` is not sure, then fills with `GIT_LFS_SKIP_SMUDGE=1`. A
  push fails at once without a stored credential (`GIT_TERMINAL_PROMPT=0`); the
  authentication failures are read by `PUSH_AUTH`'s lines.
- **Errors in the log** [built: `crates/server/src/service/error.rs`
  `logged()`]: an exhaustive match; `Git(_)` logs `git failed: <code>`, the fixed
  texts log their message [ruling S3].
- **The client** [built: `crates/client/src/api/mod.rs`]: a mutation waits 120 s;
  a long operation (`fetch_long_op`) 30 minutes.
- **The sign-in service** [built, A2 plan 1]: a row `plugin:<id>` per plugin
  with a sign-in or a secret with hosts (none otherwise), its `state`
  (`signed_in`, `signed_out`, `refused`, `unknown`, `unchecked`, …), its
  `message` and how to sign in. `signed_in` says a token is set, not that the
  host accepts it (decision 147). A "provider" there is `[provides.secrets]`
  only, so a host plugin keeps its `plugin:<id>` row.
- **B4** (not merged): a container agent has `delivery` (`{commit, branch,
  remote, at}`) once delivered; Deliver pushes from a fresh repository to the
  host repository's `origin` as read at Deliver (decision 150) with the
  `[container_git]` token, through a credential helper whose values reach git by
  name (`-e NAME` with no value); `compare_url(remote, base, branch)` for
  `github.com`; `delivery_credential_missing` when `[container_git]` has no
  token; `CREDENTIAL_HELPER` in `engine/container.rs`; `CLONE_TIMEOUT` 10
  minutes; its credential comes through the `AgentEnvSource` trait
  (`crates/server/src/secrets/agent_env.rs`), and `AgentServiceConfig` holds no
  plugin manager.
- **Each runtime's daemon owns its plugins, sign-ins and agents** [B3, D19]; a
  daemon knows nothing of a Workspace.
- **D6** (being planned): links a record to an agent when the record's
  `repository` and `branch` equal the agent's, comparing repositories by
  `remote_identity`'s rule (D6 plan 1's Decision 17).

## Words

| Word | Meaning here |
| --- | --- |
| Host | A service that keeps git repositories and their pull requests. In the manifest, the role `[provides.host]`; a plugin that declares it is a host plugin. |
| Identity | A repository's name on its host as records write it: `github.com/octo/alpha`, lower case, as `remote_identity` reads an address. Its first part is the host's name. |
| A host's plugin | The plugin that holds a host: the first in load order whose role names it, decided once at the manager's start. |
| A repository's host | The identity read from its `origin`, and the plugin that holds that host, with what it can do now. |
| Pull request | Also a "change" (the shape `change`). Opened from a branch on the host (the head) into another (the base). |
| Clone | A new source repository made from a hosted one in a folder of the runtime's machine, by `git init` then a fetch (not `git clone`). Not B4's clone, which is an agent's working copy inside a container. |

## Approaches considered

**How a pull request is opened.**

| | What it is | Gives | Costs |
| --- | --- | --- | --- |
| A. A plugin action, bound by a role | The host role names the plugin's action that opens a pull request; a generic daemon route on the agent fills its target and inputs and starts an ordinary run | D3's plan, digest, approval sheet, conflict, Changes and audit as built; another host is another plugin; GitHub's part is GitHub's plugin | Two presses (the form, then Approve); one pull request awaiting approval per repository at a time (D3's claim) |
| B. A new contract function, `open_pull_request` | A host function in a contract 4 | Typed inputs | A WIT world, the dylib envelope and the trait change; a second approval path beside D3's |
| C. The daemon runs `gh pr create` | As Feedback's idea does | Fewest lines | Provider code in the daemon, against the rule; no approval of the request; a remote runtime needs `gh` signed in |
| D. The agent opens it | As a worktree agent does | Nothing to build | A container agent has no credential, by B4's design |

**Chosen: A** [my call]. It is "built as plugin actions" in the roadmap's words,
and it keeps GitHub's part in its plugin.

**Which record a pull request's run is on.**

- The repository's record (scope `row`, a resource of shape `repository`)
  [chosen; ruling W5]. Its id is the identity, so the daemon reads it by id; its
  claim lets two repositories each have a pull request awaiting approval. The
  cost: the repository must be one the plugin lists (GitHub's `repositories`
  setting), and two pull requests of one repository are proposed one after the
  other.
- The branch's record: the claim would be per branch, but a branch pushed
  minutes ago is not stored until the branch listing comes round (600 s for
  GitHub), and a sync of every branch before each pull request is slow.
- No record (scope `resource`): one claim for that action, so one awaiting
  proposal blocks every other pull request of the plugin for up to 24 hours.

**Where the clone's provider part lives.**

- The plugin gives each repository record its clone address (role `clone_url`)
  and declares the git credential in its role; the daemon's generic clone takes
  the address and the credential and runs git [chosen; call 18]. The plugin
  knows its host's addresses and conventions; the daemon knows git and the disk.
- A D3 action of the plugin: a wasm plugin cannot run git or write a folder, a
  `local` action is a command (a built-in plugin's `gh repo clone`, which names
  `gh` and runs nowhere a `gh` is missing), and a D3 outcome cannot add a source
  repository. It would need a new effect in D3's contract that the daemon
  fulfils with the same generic code.
- The daemon makes `https://<identity>.git`: no field, but a guess about every
  host's address layout in the daemon.

**Where a clone gets its credential.**

- The host role names one of the plugin's secrets for git, and a user name
  [chosen]. One sign-in serves listing, pull requests, clones and (when
  `[container_git]` is absent) B4's Deliver. The cost: the plugin's token, which
  the plugin's own requests may send only to `api.github.com`, is also given to
  git for `github.com`; the manifest says so, the plugin's status and its
  secret's row in Settings say so [ruling W3], and nothing else can widen it.
- B4's `[container_git]` for every git credential: one place, but a table named
  for containers, one token for every host, and a second sign-in to set up for
  a plugin that is signed in already.
- The owner's own git setup only: nothing to build, but nothing "from a
  provider", and nothing on a remote runtime where the owner set git up for
  nobody.

**How the daemon knows a repository's host.**

- Read from `origin` and matched to the hosts the plugins hold at each read
  [chosen]. It follows a remote the owner changes by hand, and stores nothing.
- A choice per repository, kept by the daemon (the architecture's "[my call:
  the choice is per repository]"). It would need a column, a screen and a rule
  for a choice that disagrees with the remote. An override can be added later
  without changing the wire's `RepoHost`.

## The design

### The host role (H1)

```toml
# Every key shown; GitHub's values (plugins/github/plugin.toml):
[provides.host]
hosts = ["github.com"]                                      # the git hosts this plugin serves
git = { secret = "token", user = "x-access-token" }         # optional: what git is given over HTTPS
pull_request = "open_pull_request"                          # optional: the action that opens one
compare = "https://github.com/{path}/compare/{base}...{head}?expand=1"  # optional: the compare page
```

- `hosts`: 1 to 8 host names, lower case, each 1 to 253 characters of `a-z`,
  `0-9`, `.` and `-`, holding a `.`, not starting or ending with `.` or `-`, no
  port, each once. A repository whose identity starts with `<host>/` is this
  plugin's, when the plugin holds that host (below).
- `git` (optional): `secret` is one of the manifest's `[[secrets]]` keys; `user`
  is 1 to 128 characters with no control character, space or `:`. git is given
  the secret's value as the password and `user` as the user name, over HTTPS,
  only for `https://<host>` of a host the plugin holds. Without `git`, the
  daemon gives git nothing of the plugin's.
- `pull_request` (optional): the id of one of the plugin's `[[actions]]`, which
  must be `effect = "remote"`, `applies_to = { resource = <a resource of shape
  repository>, scope = "row" }`, and declare these inputs and no other required
  one:

  | Key | Type | Required | What the daemon gives |
  | --- | --- | --- | --- |
  | `head` | `text` | yes | the branch to merge |
  | `base` | `text` | yes | the branch to merge into |
  | `title` | `text` | yes | one line |
  | `body` | `text` | no | the description |
  | `draft` | `bool` | no (may be left out of the action) | open it as a draft |
  | `closes` | `text` with `options_from` a resource of shape `ticket` | no (may be left out) | a stored ticket's id |

- **The id rule** [ruling W5]. A host's resources of shape `repository` give
  each record the id `remote_identity` gives that repository's address: lower
  case `<host>/<path>`. GitHub's already does. The daemon finds a repository's
  record with `get_item(<identity>)` on the bound action's resource and checks
  that its `repository` role value equals the identity; a record missing or
  whose value differs reads as "not listed". No new store query; an `origin`
  written `Octo/Alpha` finds `github.com/octo/alpha` because both sides are
  lower case. The rule is the plugin's to keep; the guide states it, and no
  manifest check can see it.
- `compare` (optional): an address starting `https://<one of hosts>/`, at most
  512 characters, holding each of `{path}`, `{base}` and `{head}` at most once
  and no other `{` or `}`; a query is allowed (GitHub's keeps `?expand=1`, which
  opens its pull request form, as B4's link does). The daemon fills `{path}`
  from `origin`'s own spelling, not the lower-case identity: the path of the
  address as written, without its scheme, user, port, trailing `/` and one
  `.git`, so a host whose paths are case-sensitive gets its own spelling
  [ruling S19]; and `{base}` and `{head}` with branch names; each
  percent-encoded but for `A-Za-z0-9-._~/` (B4's rule).
- The role is a declaration only. No function and no type on the wire is added
  and the contract does not change. Any plugin may declare it, installed ones
  too: it runs no command, and every run it leads to is approved by the owner
  with its requests shown (call 17).
- `ManifestError` gains, each with its `rule()`:

  | Variant | `rule()` |
  | --- | --- |
  | `HostBadHosts` | `[provides.host] hosts must hold 1 to 8 host names such as git.example.com, in lower case, each once` |
  | `HostUnknownSecret` | `[provides.host] git names a secret the plugin does not declare` |
  | `HostBadGitUser` | `[provides.host] git user must be 1 to 128 characters with no control character, space or colon` |
  | `HostUnknownAction` | `[provides.host] pull_request names an action the plugin does not declare` |
  | `HostBadPullRequestAction` | `[provides.host] pull_request must name a remote action on one record of a resource of shape repository, with the inputs head, base and title (text, required), body (text), and optionally draft (bool) and closes (text, options_from a resource of shape ticket), and no other required input` |
  | `HostBadCompare` | `[provides.host] compare must be an https address on one of its hosts, at most 512 characters, with {path}, {base} and {head} each at most once and no other braces` |

- The status's `provides` gains the category `host`, after `secrets`.

**Which plugin holds a host** [ruling W3] (`crates/server/src/plugins/hosts.rs`,
as `plugins/agents.rs` decides agent providers):

- Decided **once, when the plugin manager starts**, **whatever each plugin's
  enabled state**, walking its plugins in this order: the embedded plugins
  first, then the built-in plugins by id, then the installed plugins by id.
  That is not the manager's load order: `discover`
  (`crates/server/src/plugins/discovery.rs`) sorts the built-in and the
  installed plugins together by id, and `embedded_first` only puts the embedded
  ones before them, so an installed `aaa-host` loads before the built-in
  `github`. `plugins/hosts.rs` therefore orders by each plugin's `origin`
  itself (`Origin::Builtin` before `Origin::Installed`), keeping the load order
  within each. Nothing is decided again when a plugin is turned on or off.
- For each host, the first plugin whose role names it holds it. A later plugin
  that names the same host is not honoured for it, and its `not_honoured` gains
  `<host> is held by <name>, which declared it first; this plugin's
  [provides.host] is not honoured for it.` It holds the hosts no earlier plugin
  named, and its `git`, `pull_request` and `compare` apply to those only.
- So a built-in plugin's claim always wins over an installed one's.
- **The case written out.** The built-in GitHub plugin is turned off and an
  installed plugin names `github.com`. The installed plugin is still not
  honoured for `github.com`, which stays GitHub's, and GitHub is off. Every
  repository on `github.com` then reads `plugin_off` with `GitHub serves
  github.com and is turned off. Turn on GitHub to open pull requests and clone
  with its sign-in.`; `Open pull request…` is not offered; a clone of a
  `github.com` address uses the machine's own git setup, with no credential of
  SmithAgents'; Deliver falls back to nothing (B4's `[container_git]` only).
- **Where the secret goes, said.** `PluginStatus` gains `git_hosts` (the hosts
  it holds whose role has `git`; empty for none; never changes while the daemon
  runs, so `plugin_updated` leaves it out), and the secret's `SecretStatus` in
  `GET /v1/secrets` gains `git_hosts` (the hosts git is given this secret for).
  The app shows, under the plugin's hosts and on the secret's row in Settings,
  `Also given to git for github.com.` (the hosts joined with `, `).

### The role `clone_url` (H2)

The shared vocabulary gains the role `clone_url`: "An address `git clone` takes
over HTTPS for this repository", on a `text` field, optional on the shape
`repository` (the shape's needed roles are unchanged). A record's value is used
only when it is an address the clone takes (below) and `remote_identity` reads
it as the record's own `repository` value.

### A repository's host (H3)

`GET /v1/repos/hosts` answers one `RepoHost` per repository with source control,
in the order `GET /v1/repos` lists them (a plain folder has no entry):

```json
[
  { "repo_id": "6f1c0b2e-2d4a-4c55-9a51-0c3e8f2b7d10",
    "identity": "github.com/octo/alpha", "plugin_id": "github", "plugin_name": "GitHub",
    "state": "ready", "message": null, "pull_requests": true, "listed": true },
  { "repo_id": "0b7d3a91-5e2f-4f60-8c1d-7a4b9e6c2f35",
    "identity": "git.example.com/team/beta", "plugin_id": null, "plugin_name": null,
    "state": "no_plugin", "message": "No plugin serves git.example.com.",
    "pull_requests": false, "listed": false }
]
```

| `state` | When | `message` |
| --- | --- | --- |
| `ready` | the plugin holding the host is on and can run | none |
| `plugin_off` | the plugin holding the host is turned off | `<plugin> serves <host> and is turned off. Turn on <plugin> to open pull requests and clone with its sign-in.` |
| `unavailable` | the plugin holding the host is on but cannot run (needs setup or settings, failed, stopped) | `<plugin> cannot run now: <its status's sentence>` |
| `no_plugin` | no plugin holds the host | `No plugin serves <host>.` |
| `no_remote` | no `origin`, or one that names no hosted repository (a folder, a `file:` URL) | `This repository has no remote named origin on a host.` |
| `unreadable` | `origin` could not be read in its time | `This repository's remote could not be read in time.` |

- `identity` is `null` for `no_remote` and `unreadable`; `plugin_id` and
  `plugin_name` are the holder's for `ready`, `plugin_off` and `unavailable`.
  `pull_requests` is whether the holder's role binds `pull_request`; `listed`
  is whether that action's resource has the record the id rule finds. Both are
  `false` unless `ready`.
- The reads are `repo_identity`'s, with its bounds: a repository not read in
  time is `unreadable`, and the answer still comes within 15 s.
- No event: the app reads the route when it connects, after it adds a
  repository or turns source control on or off, and on `plugin_updated`.
- The resolution is one function (`host_of(repo) -> RepoHost`), used by this
  route, the pull request routes, the clone and B4's meeting. It is built on
  `git::origin_url` (`crates/server/src/git/repo.rs`: the first non-empty,
  trimmed line of `remote.origin.pushurl`, else of `remote.origin.url`, without
  its user information) and `remote_identity` (`repo_identity.rs`), with the
  bounds `repo_identity` already puts on that read. The comparison rule lives
  in `remote_identity` (D6 plan 1's Decision 17), so A3 and D6 share one
  function, not two readings of one rule [D6 pre-flight S2].

### GitHub as the first host (the plugin's part)

All of this section is `plugins/github` [rule]. Its manifest gains two actions,
which D3 as built already reads (plan 1), and, once H1 and H2 exist, the role
above and the clone address field (plan 3):

```toml
[[actions]]
id = "open_pull_request"
label = "Open pull request"
effect = "remote"
applies_to = { resource = "repository", scope = "row" }
inputs = [
  { key = "head", label = "Branch", type = "text", required = true },
  { key = "base", label = "Into branch", type = "text", required = true },
  { key = "title", label = "Title", type = "text", required = true },
  { key = "body", label = "Description", type = "text", multiline = true },
  { key = "draft", label = "Open as a draft", type = "bool" },
  { key = "closes", label = "Closes issue", type = "text", options_from = { resource = "issue" } },
]

[[actions]]
id = "create_issue"
label = "New issue"
effect = "remote"
applies_to = { resource = "issue", scope = "resource" }
inputs = [
  { key = "repository", label = "Repository", type = "text", required = true, options_from = { resource = "repository" } },
  { key = "title", label = "Title", type = "text", required = true },
  { key = "body", label = "Description", type = "text", multiline = true },
  { key = "labels", label = "Labels", type = "tags" },
]

# The repository resource gains (plan 3):
[[resources.fields]]
key = "clone_url"
label = "Clone address"
type = "text"
role = "clone_url"
```

So, as soon as the two actions ship, "Open pull request" is offered on a
repository's row in the Repositories tool and "New issue" in the Issues tool's
toolbar, by D3's app as built (`crates/app/src/actions_vm.rs`
`record_actions` and `toolbar_actions`; `form_vm.rs` draws `bool`, `tags` and
`options_from` inputs), with no daemon change; the agent route below later
starts the first with what it knows.

**The clone address** (plan 3): `repos.rs` reads GitHub's `clone_url` and keeps
it only when it is `https://github.com/<owner>/<name>.git` for the record's own
repository (else the field is left out).

**`open_pull_request`'s plan** (`plugins/github/src/actions.rs`), in order:

1. The target's id is `github.com/<owner>/<name>` with both parts as
   `valid_repo` checks them, else refused `this record names no repository`.
   `head` and `base` are 1 to 1,024 bytes with no control character, else the
   plugin's input error. Each is put in a path or a query percent-encoded but
   for `A-Za-z0-9-._~/`, so a branch `agent/mercury-1a2b3c4d` keeps its `/`.
2. `GET /repos/<owner>/<name>/branches/<head>`, through a reader of the plan's
   own that answers a 404 as such (`http::get` turns it into a settings error)
   [ruling S16]: 404 is refused `<head> is not on GitHub in <owner>/<name>: push
   or deliver it first.`; 200 gives the commit (`commit.sha`, 40 hex digits,
   else `GitHub sent an unexpected answer`).
3. `GET /repos/<owner>/<name>/branches/<base>`, through the same reader: 404 is
   refused `<base> is not a branch of <owner>/<name> on GitHub.`
4. `GET /repos/<owner>/<name>/pulls?state=open&head=<owner>:<head>&base=<base>&per_page=1`:
   an entry is refused `Pull request #<n> from <head> into <base> is open
   already: <its html_url>.` (the link only when `link()` keeps it).
5. `closes`, when given: `github.com/<owner>/<name>#<n>` of the same repository,
   else refused `The issue to close is not in <owner>/<name>.`
6. The plan: summary `Open a pull request in <owner>/<name>: <head> into
   <base>`; details, in order, `<head> is at <first 7 of the commit> on GitHub
   now.`, `Opened as the account of the GitHub sign-in.`, `As a draft.` (when
   `draft`), `It closes #<n> when it merges.` (when `closes`); one request, `POST
   https://api.github.com/repos/<owner>/<name>/pulls` with the JSON `{"title",
   "head", "base", "body", "draft"}`, whose `body` is the input's text followed,
   when `closes` is given, by `\n\nCloses #<n>` (GitHub's word, written by the
   plugin); `source_version` the head's commit.

So a push to the branch between the proposal and the approval is a conflict:
nothing is sent and the new plan, naming the new commit, waits for a fresh
decision (call 7). A pull request opened meanwhile (by the agent, by hand)
refuses the plan asked again at approval, and nothing is sent.

**`open_pull_request`'s outcome**: 200 or 201 is done, `Opened pull request
#<number>` (`Opened a pull request` when the answer has no number), its
`html_url` as `link()` keeps it, and `sync = ["pull_request"]`, so the new pull
request is listed at once. 401 is a rejected token; 403, 404, 410 and 422 are
refused with `GitHub refused: <message>`, where `<message>` is the answer's
`message` followed, when its `errors` array's first entry has a string
`message`, by `: ` and that (the two cut to 200 characters together: GitHub says
why in `errors`, as in `Validation Failed: No commits between main and
agent/mercury-1a2b3c4d`); 409 and 412 a conflict; anything else a failure
naming the status, as `comment` does.

**`create_issue`**: the `repository` input is a stored repository record's id
(checked as a target's id is). No read. The plan: summary `Open an issue in
<owner>/<name>: <title>`; one detail, `Opened as the account of the GitHub
sign-in.`; one `POST .../issues` with `{"title", "body", "labels"}` (`labels`
left out when empty). Outcome: `Opened issue #<number>`, its link, `sync =
["issue"]`; failures as `open_pull_request`'s. Its scope is the resource, so D3's
claim lets one new issue await a decision at a time; a second start is D3's
`action_in_progress`.

### From a pushed branch to a pull request (H4)

A pull request is always opened from a branch that is on the host, by the
owner's press and the owner's approval (calls 3 and 4):

```
container agent:  commits ─▶ owner: Deliver (B4: push from a fresh repository) ─▶ branch on the host
worktree agent:   commits ─▶ the agent or the owner pushes it (as today)       ─▶ branch on the host
                                                                                     │
owner: Open pull request… ─▶ GET  /v1/agents/{id}/pull-request (the draft, filled in) │
                          ─▶ POST /v1/agents/{id}/pull-request (a D3 run, proposed) ◀┘
                          ─▶ D3's approval sheet: the plugin's plan reads the branch, shows its request
                          ─▶ Approve (names the digest) ─▶ the daemon sends it ─▶ done:
                             the plugin's outcome and link, its pull requests synced
```

The daemon's side knows the agent and the role; the plugin's side knows the
host. Nothing in this section names a provider.

**`GET /v1/agents/{id}/pull-request`** answers the draft:

```json
{ "agent_id": "2c4e9a10-7b3d-4f1e-9d62-5a8c0e1f3b47",
  "repository": "github.com/octo/alpha", "plugin_id": "github", "plugin_name": "GitHub",
  "head": "agent/mercury-1a2b3c4d", "base": "main",
  "title": "Parser reads an empty file",
  "body": "## Acceptance criteria\n\n- An empty file reads as no records.\n- The error names the file.\n",
  "draft": false,
  "closes": { "id": "github.com/octo/alpha#7", "reference": "#7", "title": "Parser crashes on an empty file" } }
```

Checked in this order; the first that fails answers, each 409 but the first:

| Check | Code | Sentence |
| --- | --- | --- |
| the agent exists | `agent_not_found` (404) | as today |
| it has a branch | `no_branch` | `This agent works in its folder, with no branch, so there is nothing to open a pull request from.` |
| its intent is not a Feedback idea | `idea_pull_request` | `This agent prepared an idea. Open its pull request from its intent, with Open pull request, which pushes the idea's branch.` |
| a container agent has a `delivery` (plan 4, once B4 is on `main`) | `not_delivered` | `Deliver this agent's work first: a pull request is opened from a branch on the host.` |
| the repository's host is `ready` | `no_remote`, `remote_unreadable`, `no_host_plugin`, `host_plugin_off`, `host_unavailable` | the `RepoHost` message |
| the plugin binds `pull_request` | `host_opens_no_pull_requests` | `<plugin> serves <host> but opens no pull requests.` |
| its sign-in row, when it has one, is not `signed_out` or `refused` (H8; no row: go on [ruling S6]) | `host_signed_out` | `<plugin> is not signed in on this runtime: <the row's message>` |
| the repository is `listed` (the id rule) | `repository_not_listed` | `<identity> is not among the repositories <plugin> lists on this runtime. Check <plugin>'s settings, then try again.` |

The draft, composed by the daemon (call 8):

- `head`: the agent's branch. `base`: the agent's intent's `base_branch`, else
  the repository's default branch (a container agent: the default branch, which
  it was cloned from).
- `title`: the agent's intent's title, else `Changes from <head>`; one line by
  `text::line`, cut to 256 characters.
- `body`: the intent's accepted acceptance criteria, as `## Acceptance
  criteria`, a blank line and one `- <criterion>` line each, through
  `text::keep_lines`; empty when the agent has no intent or none is accepted;
  cut at the end of a line to fit 60 KiB (empty when not even the first fits). Nothing of the agent's chat.
- `draft`: `false`.
- `closes`: when the action declares `closes` and the agent's intent was made
  from a record (`IntentOrigin::Record`) of the holding plugin, of the resource
  `closes` takes, still stored (`get_item` by its id), whose `repository` role
  value is the identity: its id, its `reference` role value (else its id) and
  its title by `text::line` at 200 characters. Otherwise `null`.

Since the title and body go through the one text rule, a plan made of the draft
as given is never flagged `hidden_characters` (decision 118). No mention is
guarded: the owner reads the description in the form and again in the sheet
(call 9).

**`POST /v1/agents/{id}/pull-request`**, read exactly (a member it does not
know is refused):

```json
{ "title": "Parser reads an empty file",
  "body": "## Acceptance criteria\n\n- An empty file reads as no records.\n",
  "base": "main", "draft": false, "closes": true }
```

- `title` 1 to 256 characters with no line break; `body` at most 65,536 bytes
  (absent: empty); `base` a branch name git takes, not starting with `-`, at
  most 1,024 bytes; `draft` and `closes` default `false`. Otherwise 400
  `invalid_pull_request`: `A pull request needs a title of 1 to 256 characters
  on one line, a description of at most 64 KiB and a branch to merge into.`
  `closes: true` uses the draft's `closes`; with none it is the same refusal.
- A title, body or base holding a character `text::hidden` names (other than a
  line break in the body) is 400 `invalid_pull_request` too, with `The title or
  the description holds a character that is not shown, such as a joiner or a
  variation selector in an emoji, so the request could not be shown as it would
  be sent. Remove it, then try again.` [ruling S4]
- It makes the draft's checks again, then calls `start_runs` on the holding
  plugin and its bound action, with `resource` the action's resource, `targets`
  `[<identity>]` (the record the id rule found), and `inputs` `{"head", "base",
  "title", "body", "draft"}` (each given only when the action declares it) plus
  `"closes": <the record's id>` when asked.
- D3's `action_in_progress` becomes 409 `pull_request_waiting`: `A pull request
  for <identity> is waiting for a decision or being sent in Changes. Approve or
  cancel it, or wait for it, then try again.` [ruling S5] D3's other refusals
  pass through as they are.
- 200 answers D3's `ActionBatch` with its one run, `proposed` and awaiting a
  decision, or ended at once when its first plan was refused or failed (its
  `error` gives the plugin's reason: the branch is not on the host, a pull
  request is open already).

What happens next is D3's, unchanged: the sheet, the approval by digest, the
plan asked again, the send, the outcome. Nothing new is stored: the run is D3's
record, and "this agent's pull request" is D6's link (a record of shape `change`
whose `repository` and `branch` are the agent's), which the outcome's sync
brings in at once (call 10).

### Issues

- **New issue** in the Issues tool: the plugin's `create_issue`, through D3's
  toolbar, form and sheet as built. Nothing in the daemon or the app names it.
- **A pull request that closes its intent's issue**: the draft's `closes`
  (above); the closing word is the plugin's. An intent made from an issue with
  D2's "Create an intent from this" gets, when its agent's pull request merges,
  its issue closed by the host.
- Feedback keeps opening its issues with `gh`, as today (call 21).

### Clone from a provider (H5, H6)

`POST /v1/repos` takes a fourth choice:

```json
{ "path": "/path/to/alpha", "source_control": "clone",
  "clone_from": "https://github.com/octo/alpha.git" }
```

**The request.**

- `AddSourceControl` gains `Clone`; `AddRepoRequest` gains `clone_from`
  (optional, at most 2,048 bytes), which `clone` requires and the other choices
  refuse. The client sends it as a long operation (`fetch_long_op`).
- `clone_from` is an `https://` address whose `remote_identity` is an identity,
  with no user, password, port, query or fragment [ruling S8]. From a record,
  the app sends the record's `clone_url` role value; in Settings, the owner
  types it. The daemon never makes an address (call 18). An `ssh://`,
  scp-like (`git@host:path`), `http://` or `file:` address is 400
  `clone_not_https`; any other refusal is 400 `invalid_clone_source` (sentences
  in the table below).

**The folder** [rulings W2, W7]. Under `repos_lock`, the folder must be missing
or empty (`folder_not_empty`), and a clone is refused when the folder:

| Overlap | Code |
| --- | --- |
| is the folder of a stored repository | `repo_exists` (409), as today |
| is inside or around a stored plain repository | `repo_overlaps` (409), as today |
| is inside or around the daemon's home (its installed plugins, its worktrees, its caches and the clone's own template are all folders under it) | `repo_overlaps` (409) |
| is inside or around the folder of a clone in flight | `clone_in_progress` (409) |

A clone inside a stored git repository's folder is allowed, as a new git
repository is today. The path then enters the set of clones in flight, and
`repos_lock` is let go: a clone can take minutes and must not hold every other
repository change. **Every** `add_repo` choice and `set_source_control` check
that set by overlap (either path inside the other), against the given path and,
for `Git`, its resolved root, and refuse with `clone_in_progress`.

**The credential (H6).** The address's identity is resolved as for `RepoHost`.
When its host is `ready` and its holder's role has `git`, the secret is resolved
now through the secrets service (A1: a pointer, or the plugin's `from_command`),
never kept. When it resolves, the calls of step 4 below get it; when it does not, or the
host is not `ready`, git runs with the machine's own git setup and no
credential of SmithAgents' (a public repository needs none).

**The steps** (`git/clone.rs`), never through a shell, and never `git clone`:
the repository is made first and checked from inside before any call that
holds the credential [ruling W1; second round, adopted from the designer].

**One command builder** [ruling W8]. Step 3's strict read of the hook names,
its `no_hook_would_run` question and every call of steps 2 to 5 are made by one
builder, `isolated_command_with`, with a `HooksOff` made from the names read
strictly (a new constructor: its field is private, `git/exec.rs`). Its
environment removes the inherited `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`,
`GIT_CONFIG_NOSYSTEM`, `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT` and the
numbered keys for the question as for the fetch, so the check and the
credentialed calls read the same configuration. `hook_names` already takes the
`Command` it runs, so it is given this builder's; `no_hook_would_run`, which
builds its own with `untrusted_command`, gains a variant that takes this
builder.

1. **The template.** A new folder in `<home>/clone-templates/`, private and
   empty, made for this clone and removed after it, whatever its end. One left
   behind by a daemon stop is removed when the daemon next starts, which empties
   `<home>/clone-templates/` before any clone can run [my call; ruling S24].
2. **The repository, with no credential**, made as `git::init_repo` makes one
   [ruling S24]: a path with a `..` part is refused before anything is made
   (the service passes a canonical path); the topmost missing folder is noted
   first (`first_missing`); the folder is made before git runs in it; then `git
   init --template=<template> <path>` (the path is absolute, so it cannot read
   as an option). `init` runs hooks that the configuration defines (it fires
   `reference-transaction` while it writes `HEAD`), so the names are read
   before it and it carries them (Corrections from plan 2b); the empty
   template copies no hook and no configuration. The owner's `init.defaultBranch` may name the unborn
   branch; step 5 replaces it.
3. **The check, inside the new repository, with no credential.**
   `remote.origin.url` is set to the address (no user, no password) and
   `remote.origin.fetch` to `+refs/heads/*:refs/remotes/origin/*`, with `git
   config`, as `git clone` writes them. Then, on a git that runs hooks from
   configuration (2.54 and later; a version that cannot be read counts as one):
   - the hook names the configuration defines are read here, through the one
     builder, so an `includeIf "gitdir:…"` that matches the new repository is
     seen, and read strictly, as `fill_untrusted` reads them (every name
     `is_hook_name`, the read itself an error when it fails), not leniently as
     `HooksOff::read` does;
   - each is switched off by name (`switched_off`);
   - `no_hook_would_run`'s variant is asked, through the one builder with
     those switches, for every event of each call of steps 4 and 5
     (`CLONE_EVENTS`, found as `FILL_EVENTS` was, by running those calls,
     `ls-remote` among them, with a configured hook for every event of
     `HOOK_EVENTS`; `reference-transaction` at least, to prove by test). The fetch's automatic maintenance is already
     off in `ISOLATED_CONFIG` (`maintenance.auto=false`, `gc.auto=0`), so it
     adds no event of its own.

   When any answer is not sure (a hook git would still run, a name an argument
   cannot hold, a configuration that cannot be read, a question git cannot
   answer), the clone is **refused before any call that holds the
   credential**: 409 `clone_hooks_would_run`, and the take-back removes what
   `init` made. It never goes on without the credential instead: the same
   address would then answer differently depending on a hook (call 25).
4. **The calls that hold the credential**, all after the check, each with
   step 3's switches and the host-scoped helper:

   ```
   git <ISOLATED_CONFIG, hooks switched off by event and by name>
       -c credential.helper= -c credential.https://<host>.helper=<HELPER>
       ls-remote --symref origin HEAD
   git <the same> fetch --no-recurse-submodules origin
   ```

   - **The remote's `HEAD`: `git ls-remote --symref origin HEAD`** [my call,
     call 28]. It writes nothing in the repository, so it fires no hook of its
     own, and its answer (the `ref: refs/heads/<name>` line) is checked by the
     daemon before anything is made from it [ruling S27]: only the first `ref:`
     line is read; its target must start with `refs/heads/`; the name after it
     is at most `MAX_BRANCH_BYTES` and is checked as `require_push_name`
     (`git/commit.rs`) checks a branch: not starting with `-` or `+`, and a
     name `git check-ref-format --branch` takes; anything else answers
     `no_default_branch`. Asked first, it meets a refused sign-in or
     an empty repository before anything is downloaded. `git remote set-head
     origin --auto` would also ask the host, but writes
     `refs/remotes/origin/HEAD` itself from an answer the daemon has not seen,
     and fires a `reference-transaction`. A remote that names no `HEAD` branch
     (an empty repository, a detached `HEAD`) answers `no_default_branch`, as
     today.
   - **The fetch**: every branch into `refs/remotes/origin/`, and the tags that
     point into them, as `git clone` takes; no submodule.

   Both run with `isolated_command_with`'s environment plus
   `GIT_TERMINAL_PROMPT=0`, `SMITHAGENTS_GIT_USER` and `SMITHAGENTS_GIT_TOKEN`.
   `<HELPER>` is the helper B4 made, one constant in `git/credential.rs` (S9,
   below), an argument that holds no secret: `!f() { test "$1" = get || exit 0;
   echo "username=$SMITHAGENTS_GIT_USER"; echo
   "password=$SMITHAGENTS_GIT_TOKEN"; }; f`. Every `-c` comes before the
   subcommand, so it is for that command only and written to no file; the
   design never writes a credential with `git config`, `git clone -c` or
   `--config` [ruling S14]. The empty `credential.helper` first empties the list
   the owner's files made, URL-scoped helpers too, so no helper of theirs is
   asked for the token or stores it (git tells every helper to store a
   credential that worked); the helper is set for `https://<host>` alone, so a
   rewrite to another host (an `insteadOf`) or a redirect gives it nothing.
   Inherited `GIT_CONFIG_*` is removed, so nothing adds a helper after the
   emptied list; `GIT_ASKPASS=""` and `GCM_INTERACTIVE=never` keep every prompt
   shut, with or without a credential. Without a credential the two credential
   `-c` and the two variables are left out, and the owner's helpers serve as
   they do for the daemon's other isolated git.
5. **The default branch, with no credential**, through the one builder with
   step 3's switches, in this order: `git branch --track <name>
   refs/remotes/origin/<name>` (the local branch at the remote's `HEAD`,
   tracking it; `<name>` was checked in step 4); `git symbolic-ref
   refs/remotes/origin/HEAD refs/remotes/origin/<name>`; and **last** `git
   symbolic-ref HEAD refs/heads/<name>` [ruling S23]: no call of this step runs
   after `HEAD` moves, so none reads an `includeIf "onbranch:<name>"` that step
   3 did not see. They leave the repository as `git clone` does, so
   `validate_repo` reads `<name>` as the default branch. A `<name>` the fetch did not bring is `clone_failed` with the line
   `the host's default branch was not fetched`.
6. **The checkout, with no credential.** `fill_untrusted` in the new
   repository, as it is, on `untrusted_command` [my call, call 29; the
   pre-flight's advice]: it reads the hook names again with the new `HEAD`
   (so an `onbranch` include is seen now), asks for `FILL_EVENTS` and fills
   with `GIT_LFS_SKIP_SMUDGE=1`, all through its own one builder, so it is
   consistent with itself, and it holds no credential. Its `NotSafe` is the
   same refusal, `clone_hooks_would_run`.
7. **The registration**, under `repos_lock` again: the overlap checked again,
   then the folder registered as `Git` registers one (`validate_repo`, its
   default branch from step 5), saved, and answered as `Repo`. `origin` is the
   address given, with no user and no password, which is what B4's
   `needs_remote` and `remote_not_https` checks want. The path leaves the set of
   clones in flight.

**Bounds.** 10 minutes for steps 2 to 6 together (`CLONE_TIMEOUT`, S9), then git
and what it started are killed (its own process group). What git prints is read
up to 64 KiB and only its last line is kept, masked (the token's value, when
given, by the `Masker` turns use) and cut to 200 characters.

**Failures**, each with nothing left behind that the clone made, from `init`
on: the take-back removes what the clone made, as "Corrections from plan 2b",
item 7, says [ruling S24]; it **never** runs on a folder that is, or holds, a
stored repository's folder: it leaves it and answers the code [ruling W7].

- 409 `clone_hooks_would_run` (step 3, before any credentialed call; or step 6,
  after the fetch, with no credential in the fill's environment).
- 502 `clone_refused` when git's output holds one of `PUSH_AUTH`'s lines.
- 502 `clone_failed` for any other failure of git, a time-out included; when the
  line is a "not found" (a host that hides a private repository answers so), the
  sentence adds that it may need a sign-in [ruling S7].
- 400 `no_default_branch` (step 4), as today's code answers it.
- A registration that fails after the clone answers its own code as today
  (`repo_overlaps`, …), after the take-back.
- **A daemon stop during a clone** kills git (`kill_on_drop`), and the take-back
  may not run; the leftover folder then answers `folder_not_empty` to the next
  try, and the owner removes it [ruling S13].

**Residual** (stated, not closed): while the calls of step 4 run, other
programs of the same user on the runtime's machine can read their environment,
the token included, as with B4's push container [ruling S17]. (The two
residuals of the clone-first design, a hook question asked outside any
repository and an include that matches only the new clone, are closed by
asking inside the new repository.)

**How it relates to B4's clone.**

| | A3's clone | B4's clone |
| --- | --- | --- |
| What it makes | a source repository of the runtime | one container agent's working copy |
| Where | a folder of the runtime's machine, by the daemon's isolated git | the agent's volume, by a setup container |
| From | an https address: a record's `clone_url`, or typed | the source repository's `origin` |
| Credential | the host role's `git`, else the machine's own setup | `[container_git]`, else (after this part) the host role's `git` |
| Helper | scoped to `https://<host>` | scoped to `https://<host>` once B4 plan 2 Task 6 is built (W4(c)) |
| What uses it after | agents of either isolation; B4 clones from its `origin` | the agent's turns; Deliver pushes from it |

They share the helper text and the time bound (`git/credential.rs`), the rule
that a value reaches git only by name, and (after this part) where the
credential comes from. A container agent on a cloned repository works
unchanged: its repository has an https `origin`.

**One owner for the shared constants** [ruling S9]. B4 is expected to merge
first, so plan 2b moves B4's `CREDENTIAL_HELPER` and `CLONE_TIMEOUT` into
`crates/server/src/git/credential.rs`, and B4's code uses them from there. If
A3's branch merges first after all, plan 2b makes them there and plan 4 points
B4's code at them.

### Where this part meets B4 (H7) [ruling W4]

- **The hand-off, reconciled.** B4's design says "A3's `pull_request.create`
  takes `repo_id`, `branch`, `base`, a title and a body, and is proposed from an
  agent whose `delivery` is set". Here: the operation is the host role's
  `pull_request`, bound in GitHub's manifest to the action `open_pull_request`
  (an action id cannot hold a `.`); the daemon's route takes the agent's id and
  reads the repository, the branch and the base itself; the plugin is given the
  repository's record as its target and `head`, `base`, `title`, `body`,
  `draft`, `closes` as inputs (a plugin never sees a `repo_id`). `delivery` is
  read by the draft only to refuse `not_delivered` early; the plan itself reads
  the branch on the host, so a worktree agent whose branch was pushed takes the
  same path.
- **The seam** (W4(a)). `AgentEnvSource` gains a default method, the git
  credential for a host (`None` by default), implemented in the daemon's wiring,
  where the secrets service and the plugin manager both are; `AgentServiceConfig`
  gains no field. B4's `git_env_for` takes the remote, so it can ask for its
  host.
- **The credential** (call 14). `[container_git]` keeps winning when it has a
  token. When it has none, B4's clone and Deliver use the host role's `git`
  credential for the host of the `origin` they clone from or push to, through
  that seam, resolved at that moment and given to the setup or push container by
  name as `[container_git]`'s is. `delivery_credential_missing` then means
  neither exists, and reads: `Delivering needs a token for <host>. Sign in to
  <plugin> on this runtime, or add [container_git] with a token to
  secrets.toml.` (with no holder on: `Delivering needs a token for <host>: add
  [container_git] with a token to secrets.toml.`). A role secret that does not
  resolve (`gh auth token` failing, for one) answers `delivery_credential_missing`
  too, with `<plugin>'s sign-in on this runtime: <its sign-in row's message>`
  after the sentence (W4(b)). A public repository still clones with neither.
- **The scope inside B4's containers** (W4(c), moved into B4). B4 plan 2 Task 6
  (the first task that runs `SETUP_SCRIPT` with a real remote) passes the host
  as one more positional parameter to both of its scripts and scopes their
  helper to `credential.https://<host>.helper`, with Task 1's `one_shot_args`
  tests updated. A3's plan 4 rewrites no script.
- **The compare link** (call 20). B4's `compare_url`, which builds a
  `github.com` address in the daemon, is answered instead from the holding
  plugin's role: its `compare` address filled as H1 says, else `null` (the app
  then shows no `Open compare page`). GitHub's manifest declares GitHub's
  address with `?expand=1`, and `{path}` keeps `origin`'s spelling, so what the
  owner sees does not change [ruling S19]. The role is read through W4(a)'s
  seam, so B4's agent service needs no plugin manager.
- **The B4 tests plan 4 rewrites** (W4(d)): the test that pins
  `delivery_credential_missing`'s sentence (B4 plan 2's test of it), and
  `compare_url`'s tests of the pure function, which become tests of the
  role-filled address.
- **The app**: after a delivery, beside `Open compare page`, the notice offers
  `Open pull request…` when the repository's host is `ready` with
  `pull_requests` and `listed`.
- **Order.** These tasks are in plan 4, built once B4's plans are on `main`; if
  B4 has not merged when plan 4 starts, they become a plan of their own after B4
  (W6).

### Where this part meets A2, B3 and D6

- **A2 (H8).** A host's sign-in is its plugin's row (`plugin:<id>`), as A2
  built it: the app's sign-ins list shows it, and how to sign in is the row's.
  The draft refuses on `signed_out` and `refused`; `unknown` and `unchecked` go
  on (the plan's own read then says); a plugin with no row goes on [ruling S6].
  A clone never refuses for a sign-in: it tries, and `clone_refused` names the
  row. The git credential is resolved by the secrets service each time it is
  needed and handed to git by name; nothing is stored. A2 plan 2 changes no
  plugin row; A2's agent assignment is not touched.
- **B3.** Everything here is one daemon's: an agent's pull request goes through
  the plugin and the sign-in of its own runtime's daemon; a clone lands on the
  runtime whose daemon was asked; `RepoHost` answers B3's D15 with an identity
  per repository, so a later view can group "the same repository on 3
  runtimes". Nothing is moved or shared between runtimes.
- **D6.** No pointer to a pull request is kept on the agent: D6's link of a
  `change` record to the agent with the same `repository` and `branch` is "its
  pull request", for worktree and container agents alike. Both parts compare a
  repository through the same two functions: `git::origin_url` reads the
  remote, and `remote_identity`, where D6 plan 1's Decision 17 puts the rule,
  makes the identity, compared whole-string. `host_of` calls them; it does not
  restate the rule [D6 pre-flight S2].

### The app (H9)

Every sentence below is the app's constant or the daemon's text, as D3's app
plan rules; none names a provider.

**Settings, Source repositories.**

- The "Add repository" choices (`ADD_CHOICES`) gain a fourth, `A clone of a
  hosted repository`. With it the form shows a field `Address`, placeholder
  `https://git.example.com/team/alpha.git`, and the help `The repository's https
  address. It is cloned into the folder above, which must be missing or empty
  and outside SmithAgents' own folder. A plugin that serves the host gives its
  sign-in; a public repository needs none.` The button reads `Clone`; while it
  runs, `Cloning <identity>…`, and the form stays busy until the answer (up to
  the client's 30 minutes). A refusal shows its sentence.
- Each row with source control gains one line from its `RepoHost`: `ready`:
  `<plugin name> · <identity>`; otherwise the identity, when there is one, then
  ` · ` and the message.

**Settings, Plugins and Secrets**: a plugin with `git_hosts`, and each secret
row with `git_hosts`, shows `Also given to git for <hosts>.` [ruling W3].

**A record of shape `repository`** (GitHub's Repositories tool, and any other
plugin's):

- A host action `Clone to <runtime name>…`, offered when the record has a usable
  `clone_url` role value and `GET /v1/repos/match` for its `repository` value
  gives no repository. Its dialog: title `Clone <identity>`; field `Folder on
  <runtime name>`; help `A folder that is missing or empty, outside SmithAgents'
  own folder. The repository is added to Source repositories.`; buttons
  `Cancel` and `Clone`. Done: `Cloned <identity> into <path>.`
- The plugin's own row actions (GitHub's `Open pull request`), with D3's form, as
  built.

**An agent** (the chat header):

- `Open pull request…` for an agent with a branch whose repository's host is
  `ready` with `pull_requests` and `listed` (a container agent once delivered);
  not for an agent of a Feedback idea. Pressing it reads the draft; a refusal
  shows its sentence in the header's notice line.
- The form: title `Open a pull request`; first line `From <head> into <base> on
  <identity>. Nothing is sent until you approve the request <plugin name>
  plans.`; fields `Title`, `Description` (several lines), `Into branch`, a box
  `Open as a draft` (when the action declares `draft`), and, when the draft has
  `closes`, a box, ticked, `Close <reference> when it merges: <title>`; buttons
  `Cancel` and `Review plan…`, which Enter never presses (D3's rule). `Review
  plan…` posts the start and opens D3's approval sheet on the run it answers;
  `pull_request_waiting`, `invalid_pull_request` and the others show their
  sentence in the form.
- After the run is done, D3's notice says the outcome with its link, and D6's
  link shows the pull request on the agent.

**The guides** (plan 4) [ruling S12]: a new `docs/hosts.md` (the rule, what a
host plugin declares, the id rule, which plugin holds a host and the built-in
case, the repository's host line, opening a pull request and what is approved,
the clone with its steps, its hooks refusal and where its credential goes and
does not, the residuals, the meeting with Deliver, what is not built);
`docs/plugins.md` gains `[provides.host]` and the role `clone_url` under its
roles (its GitHub table gains the two actions in plan 1 [ruling S22]); its "Not built yet"
gains: pushing a worktree agent's branch, Feedback through the role, forks,
merges, clones over SSH or to a port. The guide says that an older daemon loads
an installed plugin's `[provides.host]` without the role, with a note [ruling
S1]. Every sentence passes the vocabulary tests.

### What the daemon logs [ruling S3]

The new `ServiceError` variants (the pull request refusals, `clone_not_https`,
`invalid_clone_source`, `clone_in_progress`, `clone_hooks_would_run`,
`clone_refused`, `clone_failed`) are placed in `logged()` so that each logs its
**code only**: never the identity, the path, the address, git's output, a
plugin's sentence or a value. A test reads the log after a refused and a failed
clone. Beside that: a clone logs its step and the plugin id when a plugin holds
the host; a pull request route logs the agent's id, the plugin id, the run's id
and the code. D3's run lines are unchanged.

### Every sentence the daemon writes (new)

| Code | Status | Sentence |
| --- | --- | --- |
| `no_branch` | 409 | `This agent works in its folder, with no branch, so there is nothing to open a pull request from.` |
| `idea_pull_request` | 409 | `This agent prepared an idea. Open its pull request from its intent, with Open pull request, which pushes the idea's branch.` |
| `not_delivered` | 409 | `Deliver this agent's work first: a pull request is opened from a branch on the host.` |
| `no_remote` | 409 | `This repository has no remote named origin on a host.` |
| `remote_unreadable` | 409 | `This repository's remote could not be read in time.` |
| `no_host_plugin` | 409 | `No plugin serves <host>.` |
| `host_plugin_off` | 409 | `<plugin> serves <host> and is turned off. Turn on <plugin> to open pull requests and clone with its sign-in.` |
| `host_unavailable` | 409 | `<plugin> cannot run now: <its status's sentence>` |
| `host_opens_no_pull_requests` | 409 | `<plugin> serves <host> but opens no pull requests.` |
| `host_signed_out` | 409 | `<plugin> is not signed in on this runtime: <the row's message>` |
| `repository_not_listed` | 409 | `<identity> is not among the repositories <plugin> lists on this runtime. Check <plugin>'s settings, then try again.` |
| `pull_request_waiting` | 409 | `A pull request for <identity> is waiting for a decision or being sent in Changes. Approve or cancel it, or wait for it, then try again.` |
| `invalid_pull_request` | 400 | `A pull request needs a title of 1 to 256 characters on one line, a description of at most 64 KiB and a branch to merge into.` / `The title or the description holds a character that is not shown, such as a joiner or a variation selector in an emoji, so the request could not be shown as it would be sent. Remove it, then try again.` |
| `invalid_clone_source` | 400 | `Give the https address of the repository to clone, with no user name, password or port in it, such as https://git.example.com/team/alpha.git.` |
| `clone_not_https` | 400 | `SmithAgents clones over HTTPS: give the repository's https address.` |
| `clone_in_progress` | 409 | `A clone into this folder, or one inside or around it, is already running.` |
| `clone_hooks_would_run` | 409 | `This computer's git configuration defines hooks that would run during a clone and cannot be switched off. Clone the repository in a terminal, then add its folder as an existing git repository.` |
| `clone_refused` | 502 | with a holder: `<host> refused the clone: it needs a sign-in that can read the repository. <plugin> on this runtime: <its sign-in row's message, or "signed in">.`; without: `<host> refused the clone: it needs a sign-in that can read the repository, and no plugin on this runtime gives one for <host>, so git used this machine's own setup.` |
| `clone_failed` | 502 | `The clone of <identity> failed: <line>.`; on a "not found" line, `The clone of <identity> failed: <line>. The repository may not exist, or it needs a sign-in that can read it.`; on a time-out, `<line>` is `it did not finish in 10 minutes` |
| `delivery_credential_missing` (B4's, changed) | 409 | as in "Where this part meets B4" |

The plugin's own sentences are in its section; a run shows them through D3's
`clean_message`. `not_honoured`'s sentence and `Also given to git for <hosts>.`
are in H1.

## How it is tested (no real host, sign-in or network)

- **The plugin, by itself** (`plugins/` only): `plugins/github/tests/actions.rs`
  against `Scripted`: a plan per refusal (no head, no base, an open pull
  request, an issue of another repository), a 404 on a branch read answered as
  "not on GitHub" (S16), a branch with a `/`, the plan's request byte for byte
  with and without `draft` and `closes`, the `source_version`; outcomes for 201,
  422 with `errors`, 401, 409; `create_issue`'s plan and outcome.
  `plugins/github/tests/manifest.rs`: the manifest parses with its actions and
  no notes. Plan 3: `plugins/github/tests/repos.rs`, `clone_url` kept for the
  record's own repository and left out otherwise; the manifest test with the
  role and the field, still with no notes (it reads with `parse_strict`). The
  plugin host's contract tests run unchanged.
- **The role and the vocabulary**: manifest tests in
  `crates/plugin-protocol/tests/manifest.rs`, one per `ManifestError` above, on
  made-up manifests for `git.example.com`; every manifest without
  `[provides.host]` reads as before. The status lists `host`.
- **Which plugin holds a host** (W3): in-process plugins in load order, two
  naming `git.example.com`: the first holds it whatever its enabled state, the
  second's `not_honoured` has the sentence; turning the first off makes the
  repository `plugin_off`, not the second's; an installed plugin whose id sorts
  before a built-in's, listed before it, and the built-in still holds the host;
  a plugin holding one of two hosts; `git_hosts` on the status and the secret.
  `crates/server/tests/plugin_e2e.rs`'s assertion on GitHub's categories becomes
  "includes `context`" in plan 2a [ruling S11].
- **A repository's host**: repositories made by the test with `origin` set to an
  https address (one in mixed case, for the id rule), an scp-like one, a local
  path and none. Each state and sentence. A read that hangs (a stand-in git,
  guarded) ends `unreadable` within the bound.
- **An agent's pull request, generic**: an in-process test plugin for
  `git.example.com` whose bound action records the target and inputs it is
  given and plans one request to a loopback server: the draft, the start, the
  approval by digest, the send, `done`. A changed `source_version` between
  proposal and approval makes a conflict and sends nothing. Every refusal of
  the draft table; a title with an emoji's variation selector (S4); a record
  whose id is not lower case reads `repository_not_listed` (W5).
- **No provider in the new code** [ruling S10]: a test reads as text every file
  the plans add or change in the daemon and the app (it lists them, plan by
  plan: plan 2a's `hosts.rs`, `plugins/hosts.rs`, the new API handlers and
  service module; plan 2b's `git/clone.rs`, `git/credential.rs` and the clone's
  changes to `repo_coord.rs`; plan 4's view
  models, views and B4 changes) and finds no `github`, `gh ` or `github.com`.
- **GitHub through the daemon** (plan 4): `crates/server/tests/plugin_e2e.rs`'s
  `FakeGitHub` (loopback, `allow_insecure_loopback`) with the GitHub plugin
  linked in (`AtFake`, `LinkedRuntime`) [ruling S15] and an agent whose
  repository's `origin` names `github.com/octo/alpha`: the draft, the start, the
  plan, the approval, the send, `done`, the synced `pull_request` record; a push
  to the branch between proposal and approval (the fake's branch commit
  changed) makes a conflict. The token is in no answer, event or log (the
  existing check).
- **The clone**: a bare repository on disk and a seam for the address
  (`CloneAddress`, which a test sets to map an https address to a `file://`
  path), with the real git: the folder cloned, filled and registered, `origin`
  as given, **no credential anywhere in the new `.git/config`** [ruling S14],
  the template folder gone afterwards, the take-back of a folder made and of one
  that was empty, a take-back that leaves a folder a stored repository names
  (W7), `folder_not_empty`, each overlap of the folder table (W2: a folder under
  the daemon's home, its plugins folder, its worktrees folder), `clone_in_progress`
  against a plain add, a `Git` add and `set_source_control` of a folder inside
  the clone's (W7). On a git that runs hooks from configuration, as
  `fill_untrusted`'s tests do: a configured `reference-transaction` hook that
  cannot be switched off refuses `clone_hooks_would_run` before any credentialed
  call, a hook defined only through an `includeIf "gitdir:…"` that matches the
  new folder is seen and refuses the same way, and a hook name an argument
  cannot hold refuses too; each refusal after `init` leaves nothing of what
  `init` made, missing parent folders included (S24). Every test that gives
  git a configuration gives it a scratch `HOME` (and `XDG_CONFIG_HOME`), never
  `GIT_CONFIG_GLOBAL`, which the one builder removes [ruling W8]; one test
  starts the clone with an inherited `GIT_CONFIG_GLOBAL` naming a file that
  defines a hook, and shows that the question and the calls of steps 2 to 5
  both leave that file unread. A hook defined only through an `includeIf
  "onbranch:<name>"` does not run in step 5 and is seen by step 6's check
  (S23). A remote whose default branch differs from the `init.defaultBranch`
  of the test's scratch `HOME` pins step 5: the local branch, its tracking,
  `HEAD` and `refs/remotes/origin/HEAD` are as `git clone` leaves them, and
  `validate_repo` reads the remote's branch. An empty remote, a `ref:` line
  outside `refs/heads/`, and a name starting with `-` or `+` or one
  `check-ref-format --branch` refuses (the stand-in's answers) each answer
  `no_default_branch` (S27). A template left in `<home>/clone-templates/` is
  gone after the daemon starts again (S24). A stand-in git (guarded,
  `smithagents_test_support::warm`) records its arguments and variables: the
  isolated settings, the helper list emptied first, the helper scoped to
  `https://<host>`, no value in any argument, the token only in the variables
  of step 4's two calls and only when the role's secret resolves, none in
  `init`'s, the check's, step 5's or the fill's, no credential `-c` before step
  4, `ls-remote` asked before the fetch,
  `GIT_TERMINAL_PROMPT=0`, `GIT_ASKPASS=""`, no inherited `GIT_CONFIG_*`; it
  prints a `PUSH_AUTH` line for `clone_refused`, a "not found" line for S7's
  sentence, and sleeps for the time-out (a short bound set by the test). One
  test runs the real git's `credential fill` under a scratch `HOME` whose
  configuration names a recording helper, URL-scoped and not, to show that
  the emptied list asks only the scoped helper, and asks nothing for another
  host. The log after a refused and a failed clone holds only the codes (S3).
- **B4's meeting** (plan 4): B4's fake engine records the push container's line:
  with no `[container_git]` and a resolving host credential, `-e
  SMITHAGENTS_GIT_TOKEN` with no value and the token in the engine's variables
  only; with neither, `delivery_credential_missing` with the new sentence; with
  a role secret that does not resolve, the sentence and the row's message;
  `compare_url` from a test plugin's `compare`, and `null` without one.
- **The app**: GPUI-free view models for the clone choice, the host line, the
  record's clone action, "Also given to git for …", the pull request form and
  its texts, headless (`#[gpui_kit::test]`); the client's calls against a
  loopback server.

## Compatibility

- **Protocol**: `smithagents_core::PROTOCOL` is raised once on the branch, by
  plan 2a; plan 2b's wire changes ride on that raise, since plans 2a to 4 merge
  once (the hosts route, `git_hosts` on the plugin's status and the secret's, the clone
  choice, `clone_from`, the draft and its start). New wire types each get one
  line in `wire_types!` (`tools/contractgen/src/lib.rs`), in name order:
  `ClosesIssue`, `OpenPullRequest`, `PullRequestDraft`, `RepoHost`,
  `RepoHostState`; the generated files and `WIRE_SCHEMA_HASH` change with them.
  An app and a daemon of different numbers refuse each other, as today. Plans
  1 and 3 change no wire type; plan 4 none (B4's `DeliverAnswer` keeps its
  `compare_url`; only its source changes). Plans 2 to 4 merge together (W6), so
  `main` sees one raise.
- **Migration**: none. Nothing new is stored: a clone is a repository row as
  today, a pull request's run is D3's record, its link is D6's, and which
  plugin holds a host is decided at each start.
- **The manifest** [ruling S1]: plan 1's two actions load on today's daemon. A
  daemon before plan 2a loads a manifest with `[provides.host]` or `role =
  "clone_url"` with a note (an unknown field, an unknown role) and without the
  role; only `parse_strict` refuses them. Plan 3 follows plans 2a and 2b because
  `plugins/github/tests/manifest.rs` reads GitHub's manifest with
  `parse_strict` and expects no note; GitHub's manifest ships with the daemon,
  so the two always match in a build. An installed plugin that declares
  `[provides.host]` loads on an older daemon without the role, with a note; the
  guide says so.
- **The contract**: unchanged; GitHub stays at contract 2.
- **`secrets.toml`**: unchanged. `[container_git]` keeps its meaning and wins.
- **B4's texts and code**: `delivery_credential_missing`'s sentence changes;
  `git_env_for` takes the remote; `CREDENTIAL_HELPER` and `CLONE_TIMEOUT` move to
  `git/credential.rs` (S9); `compare_url` reads the role.

## Suggested split into plans

Five plans, each at most twelve tasks; plans 1 and 3 touch nothing under
`crates/` [rule]: plan 3 only `plugins/`, plan 1 `plugins/` and, in one task,
`docs/plugins.md` [ruling S22]. Plan 1 merges alone; plans 2a, 2b, 3 and 4 are built on one branch and
merge into `main` together, as decision 159(c) ruled for A2 [ruling W6]. Their code
meets the lints rules.md lists and raises no counted warning.

1. **GitHub's pull requests and issues** (`plugins/github` and
   `plugins/github-wasm` only, but for one task that touches only
   `docs/plugins.md`; about 6 tasks).
   `open_pull_request` (plan with its own 404 reader, outcome, `Closes #n`);
   `create_issue`; their tests against `Scripted` and the manifest test; the
   plugin host's contract tests run; the guide's GitHub table gains the two
   actions, so it does not lag [ruling S22]; nothing under `crates/`. Needs only D3
   (merged); can be built and merged now. The two actions are usable at once
   from the Repositories and Issues tools.
2a. **The generic host pieces in the daemon** (`crates/plugin-protocol`,
   `crates/core`, `crates/server`, `crates/client`, `tools/contractgen` and the
   generated files; nothing under `plugins/`; about 8 tasks) [rulings S11,
   second round]. H1 the table, its checks, the `host` category, and the
   `plugin_e2e.rs` assertion made "includes `context`"; H2 the role; W3 which
   plugin holds a host, ordered on `origin`, with `not_honoured` and
   `git_hosts`; H3 `host_of` and `GET /v1/repos/hosts` with the client's call
   and the wire, and the `PROTOCOL` raise; H4 in two tasks: the draft with H8
   and the id rule, then the start with every refusal; the generic end-to-end
   with a test plugin for `git.example.com`; the no-provider-name test. Needs A2
   plan 1 and D3 (merged); planned once B4 plan 2 is on `main` or its shape is
   fixed.
2b. **The clone** (H5 and H6; the same folders as 2a, nothing under `plugins/`;
   about 6 tasks), on the same branch after 2a [second round]. H6
   `git/credential.rs` with B4's constants (S9) and the `credential fill` test;
   steps 1 to 3 (the template and its folder, `init` as `init_repo` makes one,
   `origin`, the one builder with `HooksOff`'s new constructor and
   `no_hook_would_run`'s variant (W8), the hooks check inside the new
   repository, `CLONE_EVENTS`); steps 4 and 5 (`ls-remote --symref`, the fetch,
   the default branch and its tracking, with the test whose remote branch
   differs from `init.defaultBranch`); step 6 and the take-back from `init` on;
   `POST /v1/repos` with `clone`, the folder table, the in-flight set across
   every add and `set_source_control`, step 7, the new variants in `logged()`,
   the client's long operation.
3. **GitHub as a host** (`plugins/github` only; about 3 tasks).
   `[provides.host]` with `hosts`, `git`, `pull_request` and `compare`; the
   `clone_url` field with its role, read in `repos.rs`; their tests. Built on
   the branch of plans 2a and 2b, after their tasks.
4. **Hosts in the app, GitHub through the daemon, the meeting with Deliver and
   the guides** (`crates/` and `docs/`; about 11 tasks). `RepoHost` in the
   app's model and the repository rows; "Also given to git for …"; the clone
   choice in "Add repository"; `Clone to <runtime>…` on records of shape
   `repository`; the agent header's `Open pull request…` and its form, then D3's
   sheet; the `FakeGitHub` end-to-end; the guides (S12); its three B4 tasks: the
   `AgentEnvSource` seam with `git_env_for(remote)` and the credential fallback
   with W4(b); the compare link from the role with the notice's `Open pull
   request…`; the draft's `not_delivered` check, each rewriting the B4 tests
   W4(d) names. It rewrites no script (W4(c) is B4's). If B4 has not merged when
   plan 4 starts, the three B4 tasks become a plan of their own after B4.

## Real runs this part needs

The coordinator makes them; a test never does. Each that writes to a real host
needs the owner's word, a scratch repository the owner owns, and GitHub's plugin
signed in on this computer with the owner's own `gh`.

| | What | Whose word | Checks |
| --- | --- | --- | --- |
| R-H1 | From a branch named `agent/…` pushed by hand to a scratch repository [ruling S16]: Open pull request on a branch with no new commit (GitHub refuses: its `errors` shape is recorded), then on one with a commit and `closes` a scratch issue | the owner's | the pull request's title, body, `Closes #n` and draft flag are what the sheet showed; the owner closes both |
| R-H2 | `create_issue` on the same repository | the owner's | the issue is as shown; the owner closes it |
| R-H3 | Clone the scratch repository, made private, from its record with the plugin's sign-in, into a scratch folder; then again with the plugin turned off [ruling S7] | the owner's | the first: `.git/config` holds no credential and `origin` is the record's `clone_url`. The second: `clone_refused` or `clone_failed`, unless this machine's own git setup can read the repository; which happened is recorded. Nobody reads the owner's credential store to check it (the stand-in and `credential fill` tests show it is never asked) |
| R-H4 | After B4's own real runs: a container agent delivered with the plugin's sign-in and no `[container_git]`, then Open pull request on it | the owner's | the branch and the pull request appear; the compare link is GitHub's as before |
| R-H5 | On a remote runtime with its own GitHub sign-in: a clone and a pull request from there | the owner's | everything goes through that runtime's daemon and sign-in |
| R-H6 | On this computer's `/usr/bin/git` (2.54), through the init-first path, by a built daemon with a scratch `--home` and into a scratch folder, never the real home (a feature-branch build never opens it) [ruling S26]: a clone of a public scratch repository whose default branch is not the machine's `init.defaultBranch` | the coordinator's | the check of step 3 answers inside the new repository and the clone is not refused for want of an answer; `git hook list`'s answer is recorded; the local default branch, its tracking and `HEAD` are as `git clone` would leave them. The record says that "not refused" proves only that the question can be answered on 2.54 with this machine's configuration as it is; the refusal paths are the tests' |

Findings go to `.superpowers/roadmap/recordings/github/`, with no token, account
or private repository name kept.

## Left to the builder

- Where the host operations live (a small service beside the agent service that
  holds the plugin manager and the secrets service), and how the two pull
  request routes share their checks.
- The flags git needs on the oldest version the daemon supports for the fresh
  template, proven by a test that a hook in the owner's template folder does not
  run.
- How the take-back removes an empty folder's new contents without following a
  link out of it.
- The layout of the form and the rows, in the app's voice.

## Calls made for the owner (to verify)

1. **A host is a plugin role, `[provides.host]`, bound to the plugin's own
   actions.** Cost if wrong: the role's shape changes while only GitHub's
   manifest uses it.
2. **A pull request is a D3 run, approved like every remote run**: the form,
   then the sheet, then Approve. Cost if wrong: one press more than a button
   that opens it at once.
3. **Only the owner opens one through this part, by pressing**; never
   automatically on Deliver. This part's route is never started by an agent; a
   worktree agent still opens its own (call 5) [ruling S21]. Cost if wrong: each
   pull request through this part is a press.
4. **This part pushes nothing; worktree agents get no Deliver here** (stands,
   decision 168). A pull request is opened from a branch already on the host:
   Deliver's (B4), or a worktree agent's pushed by itself or the owner. The
   daemon pushing a worktree agent's branch would publish the owner's unpushed
   commits under it (what Feedback guards with `require_published_parents`).
   Cost if wrong: a worktree agent without its own push credential needs the
   owner to push its branch by hand first.
5. **The worktree agent's brief is unchanged**: it still opens its own pull
   request. Cost if wrong: two ways a pull request comes to exist (the plan
   refuses a second one from the same branch).
6. **The run is on the repository's record**, so the repository must be one the
   host plugin lists (GitHub's `repositories` setting), and one pull request per
   repository awaits approval at a time. Cost if wrong: a repository outside the
   setting cannot get a pull request from the app until it is added; two agents
   of one repository propose theirs one after the other.
7. **A push between proposal and approval is a conflict** (the head's commit is
   the `source_version`). Cost if wrong: a second approval after Deliver runs
   again.
8. **The draft**: the intent's title (else `Changes from <branch>`), its
   accepted criteria as the description, the intent's base branch (else the
   default), not a draft, closing the intent's ticket when it came from one of
   the same repository and plugin. Cost if wrong: wording the owner retypes.
9. **No mention guard in a pull request's text.** A zero-width space would make
   the plan "hidden characters", which the app cannot approve (decision 118);
   the owner reads the text twice before it is sent. Cost if wrong: an `@name`
   copied from a ticket notifies that person if the owner keeps it.
10. **No pointer to the pull request on the agent**: D6's link is "its pull
    request", and no migration is needed. Cost if wrong: until D6 merges, an
    agent shows its pull request only in Changes and the notice.
11. **An idea intent's agent gets no `Open pull request…`**: Feedback's own
    button does that. Cost if wrong: none seen.
12. **Clone over HTTPS only, with no port.** Cost if wrong: an SSH-only setup,
    or a host on a port, clones by hand and adds the folder as an existing git
    repository, as today.
13. **A clone's credential is the host role's `git` secret**, handed by name, on
    the fetch step only, to the daemon's isolated git through a helper scoped to
    the host, the owner's helpers emptied for that command; without one, the
    machine's own git setup. Cost if wrong: the plugin's token (from `gh auth
    token`, with its scopes) is used by git for `github.com`, beside the
    plugin's own API requests.
14. **B4: `[container_git]` wins, else the host role's credential, through a
    default method on `AgentEnvSource`; a role secret that does not resolve
    answers `delivery_credential_missing` with the sign-in row's message**
    (stands, with W4). Cost if wrong: a container delivers with the GitHub
    plugin's token, which may have more scopes than a token made for pushing.
15. **A repository's host is read from its `origin` each time**, not chosen and
    stored per repository. Cost if wrong: a column and a setting later;
    `RepoHost` keeps its shape.
16. **Which plugin holds a host is decided once, at the manager's start, in load
    order, whatever each plugin's enabled state; the first claim keeps it, so a
    built-in's wins; a turned-off holder leaves its host off rather than passing
    it on** [ruling W3; replaces "served by neither"]. Cost if wrong: to let an
    installed plugin serve `github.com` the owner must remove or rename the
    built-in's claim, which they cannot; turning GitHub off makes `github.com`
    repositories `plugin_off` instead of moving them to another plugin; a
    change of plugins takes effect at the next start.
17. **Installed plugins may declare the role** (stands). Cost if wrong: a
    third-party plugin can claim a host no built-in holds; every run it leads to
    still shows its requests and is approved, and its secret, which can only be
    the owner's own pointer, is also given to git for its hosts, as its status
    and its secret's row say.
18. **The clone is a generic host action on records of shape `repository`, not a
    plugin action** [rule's edge; stands]. The plugin's part is the address (the
    role `clone_url`) and the credential (its role's `git`); the daemon's git
    does the clone, because a plugin cannot write a folder on the runtime or add
    a source repository. Cost if wrong: making it a plugin action needs a new
    effect in D3's contract that the daemon fulfils with this same code.
19. **A new vocabulary role, `clone_url`.** Cost if wrong: one more word in the
    vocabulary; a host plugin without it gets only the typed-address clone.
20. **B4's compare link moves into the role (`compare`)** [rule's edge; stands;
    plan 4 changes B4's code once B4 is on `main`]. GitHub's address keeps
    `?expand=1`, and `{path}` comes from `origin`'s own spelling [ruling S19].
    Cost if wrong: one more key in the role; B4's agent service reads the role
    through W4(a)'s seam on `AgentEnvSource`, and B4's `compare_url` unit tests
    are rewritten as tests of the role-filled address; leaving it keeps one
    provider rule in the daemon.
21. **Feedback keeps its `gh` calls in A3** [rule's edge; stands]: provider code
    in the daemon, built before the rule. So there are two paths to a GitHub
    pull request with different gates: Feedback's `gh pr create --draft`
    (`crates/server/src/feedback/github.rs`), with no approval sheet, which the
    `idea_pull_request` refusal sends the owner to, and this part's, through
    D3's approval. They can act as different accounts: Feedback's `gh` uses the
    machine's `gh` login, which is also the plugin's default token (`gh auth
    token`), but when the owner points the plugin's token elsewhere the two
    differ [ruling S20]. "Feedback's `gh` calls move behind a plugin
    capability" is a named debt on the fix list, under the coordinator's rule.
    Cost if wrong: two ways the daemon reaches GitHub, with different gates and
    possibly different accounts, and Feedback works only with GitHub, until that
    debt is paid.
22. **The worktree brief's sentence naming GitHub stays** [rule's edge; stands].
    Cost if wrong: one word to change later; nothing functional.
23. **Clone is offered on a repository's record and in Settings, not in the New
    Workspace form.** Cost if wrong: a new Workspace's repositories are cloned
    after it is made.
24. **`New issue` is a plain plugin action in the Issues tool**, with no role
    binding: nothing in the product opens issues by itself. Cost if wrong: a
    later product feature that opens issues adds an `issue` binding to the role.
25. **A clone whose credentialed calls could run a hook is refused before any
    of them** (`clone_hooks_would_run`), the check asked inside the new
    repository that `init` made, never retried without the credential [ruling
    W1, second round]. Cost if wrong: on git 2.54 a configured hook whose name
    an argument can hold is switched off by name and does not refuse a clone
    [ruling S25]; only three things do: a hook name `is_hook_name` refuses, a
    configuration that cannot be read, or an answer from git that is not in
    the known form. On such a machine no clone is made from the app, public
    repositories included; the owner clones in a terminal and adds the folder. The same code answers the fill's own
    hooks check (step 6), which comes after the fetch with no credential in its
    environment; either way the take-back removes what `init` and the fetch
    made.
26. **A host's repository records have the lower-case identity as their id** (the
    id rule), and the daemon finds a repository's record by that id alone
    [ruling W5]. Cost if wrong: a host plugin whose service ids differ (a
    numeric id, a case-sensitive path) must still key its repository records by
    the identity, or its repositories read "not listed" and get no pull request
    from an agent; a host whose paths are case-sensitive cannot hold two
    repositories that differ only in case.
27. **Plans 2a, 2b, 3 and 4 merge into `main` together; plan 1 alone** [ruling
    W6; second round]. Cost if wrong: one large merge (about 28 tasks) to
    review at once, and the
    agent's pull request, the clone and the host line reach `main` only when
    the app's plan is done; plan 1's two actions reach it early.
28. **The remote's default branch is learned with `git ls-remote --symref
    origin HEAD`**, asked before the fetch, and the daemon makes the local
    branch, its tracking, `HEAD` and `refs/remotes/origin/HEAD` itself, as `git
    clone` leaves them [my call; second round]. It writes nothing until the
    daemon has checked the name, and fires no hook of its own. Cost if wrong: a
    host whose server does not say which branch its `HEAD` names (no `ref:`
    line) is refused `no_default_branch` where `git clone` would have guessed
    from the commit ids; the owner clones such a repository by hand and adds
    the folder.
29. **Step 6 keeps `fill_untrusted` as it is, on `untrusted_command`**, not on
    the one builder of steps 2 to 5 [my call; ruling W8 left it to the
    designer]. It reads the hook names, asks its question and fills through its
    own one builder, so it is consistent with itself, and its environment holds
    no credential; every untrusted worktree keeps the code it runs today. Cost
    if wrong: on a daemon that inherited a configuration variable, step 6 reads
    a configuration other than steps 2 to 5's, so a clone that passed step 3
    can still be refused at step 6 (after the fetch, with the take-back); no
    hook ever runs unchecked, and never beside the token.

## For the coordinator to rule

Nothing is open. Decision 168 ruled every WRONG and SMALL (S18 to S22 in its
addendum), and calls 4, 14, 18 and 20 to 22 stand. Its second round adopted the
two corrections found while applying it:

- **W3's order** is "built-in before installed, then by id", ordered on
  `origin` in `plugins/hosts.rs` (H1): the manager's own load order sorts
  built-in and installed plugins together by id.
- **W1** is the init-first clone (H5's steps): the hook names are read strictly
  inside the new repository, which closes the two residuals of asking in the
  parent folder; R-H6 checks it on `/usr/bin/git` 2.54.
- **Plan 2** is split into 2a and 2b on one branch.

The second pass of the pre-flight (W8, S23 to S27) is ruled and applied: one
command builder for steps 2 to 5 and their check, `symbolic-ref HEAD` last,
`init_repo`'s take-back, call 25's cost narrowed, R-H6 on a scratch `--home`,
and the `ls-remote` name checked as `require_push_name` checks a branch.

## Corrections from plan 1 (2026-12-06)

Plan 1 (`docs/superpowers/plans/2026-12-06-github-pull-requests-and-issues.md`) found this design wrong against the
code in these places; the plan's Decisions hold, and plans 2a to 4 read them before this text:

1. **A branch in an address** (plan 1, Decision 2): keeping `.` and `/` unescaped lets a branch part of `..` climb
   the address once the host parses it (a head of `../../../../user` would read `api.github.com/user` with the
   token). A branch with an empty, `.` or `..` part is refused before any read (Decision 3: a refusal with a
   sentence). The compare address, which also puts branches in a path, takes the same rule where `{base}` and
   `{head}` are filled in, which is the daemon's, not the plugin's ("Corrections from plan 3", item 1); `http::find`
   is for the plugin's reads and does not apply to it.
2. **`create_issue`'s summary** (Decision 10): a title may hold 64 KiB and a plan's summary at most 4 KiB; the summary
   cuts the title to 512 characters (the request sends it whole).
3. **"Anything else a failure, as `comment` does"** (Decision 5): `comment` makes every 2xx done; the two new writes do
   too.
4. **The request's members** (Decision 4): the shipped component writes them sorted by name, so past D3's 8 KiB body
   view a pull request's title and an issue's labels could be unseen; each plan says them in a detail of its own.
5. **"It closes #n when it merges"** (Decision 14): GitHub reads a closing keyword only in a pull request into the
   default branch; into another base the detail says so instead, and nothing is refused.

Also changed by plan 1's rulings: an open pull request refuses only by its own entry's `head.ref` and `base.ref`
(Decision 6).

## Corrections from fix-list 28 (2026-12-07)

Plans that read this design read this section before its text (this section is a correction, not a guide; it names
the fix-list only so the reader can find why).

GitHub declares **contract 3**, not 2. Its component is built for the world `plugin-v3` and imports `host-v3`. Three
places above reasoned from what the plugin uses, not from the world its component exports, and are wrong in that:

1. "The GitHub plugin [built]: contract 2" (about line 207).
2. The reason that contract 3's batch requests are what "this part does not need" (about lines 220-222): the plugin
   uses none of them, but its component is built from an SDK that generates `plugin-v3` only.
3. "GitHub stays at contract 2" (about line 1283).

The number is a label (which daemons accept the manifest) and the switch for actions (code-fulfilled actions are
allowed from contract 2). The host binds a component by what it exports, not by the number, and the number does not
limit host interfaces. So the label of a component built from today's SDK is 3.

The branch rule of `open_pull_request` (step 1, about line 586, "no control character") now reads "no control or
hidden character": the plugin refuses every character the SDK's `text::hidden` names, and its refusal says so.

## Corrections from plan 2a (2026-12-08)

Plan 2a (`docs/superpowers/plans/2026-12-08-generic-host-pieces.md`) found this design wrong against the code, or
against the sandbox work merged before it, in these places; the plan's Decisions hold, and plans 2b to 4 read them
before this text:

1. **`host` is the last category of `provides`** (plan 2a, Decision 2), after `isolation`, which the sandbox work put
   after `secrets`.
2. **`unavailable`** (Decision 3) names the states that exist: needs settings, setup or sign-in, failed, could not
   load; no state is "stopped". A holder that needs sign-in reads `unavailable`, so `host_signed_out` is for a holder
   that is otherwise ready while its secret now reads signed out.
3. **A bound pull-request action's `body` is a multi-line input** (Decision 17): the action-input check refuses a line
   break in an input that is not `multiline`, so the rule reads `body (multiline text)`.
4. **`git.user` and `compare` refuse a hidden character, and `compare` white space** (Decision 19); their sentences say
   "no control, hidden or white-space character".
5. **An `origin` holding a hidden character reads `no_remote` with a sentence of its own** (Decision 20): "This
   repository's remote named origin holds a character that is not shown, such as a zero-width space, so its host
   cannot be read. Set origin to its plain address, then try again." The `no_remote` sentence above is true only of
   no `origin` or one that names no hosted repository.
6. **The id rule** (Decision 6): the record lookup lower-cases the `repository` value, and the closes rule compares
   it lower-cased.
7. **The no-provider test** reads the source files the plans add, the shared test helper and the plans' own new test
   files, not every file they change (files they change already name the provider), and looks for the words `gh` and
   `glab` and any word holding `github`, `gitlab`, `bitbucket` or `gitea` ("gh " is inside "through " and "enough ").
   A file with nothing in it fails.
8. **The hanging read in tests** is a git `[include]` of a FIFO nobody writes, not a stand-in git: the daemon's git is
   the one on `PATH`, and no test changes its own environment.
9. **`not_delivered`** stays plan 4's (Decision 8), although B4 is on `main`.
10. **The app's test fakes** build `PluginStatus` and `SecretStatus` by struct literals, so they gain the new members
    (no app source changes in 2a).

## Corrections from plan 2b (2026-12-08)

Plan 2b (`docs/superpowers/plans/2026-12-08-the-clone.md`) found this design wrong or silent in these places; its
Decisions and its fix round hold, and plans 3 and 4 read them before this text:

1. **`init` runs hooks from configuration** (decision 222). "`init` runs no hook" (step 2 of "Clone from a provider")
   is false on both gits of this machine: `init` fires `reference-transaction` while it writes `HEAD`. So the names of
   the hooks the system's and the person's configuration define are read before `init`, in the empty template folder
   with `GIT_CEILING_DIRECTORIES` at the templates folder (so no repository around it is read); a failure to read
   refuses the clone as `clone_hooks_would_run` before `init`; and `init` switches each name off, as every later call
   does. The residual, accepted: a hook defined only through an `includeIf "gitdir:"` that matches the new repository
   cannot be seen from outside it and can run in `init` (on Apple's 2.54.0 the event switch does not stop it, the
   name does); that `init` holds no credential, and the read inside the new repository then finds the hook and
   switches it off for every call that holds one.
2. **The credentialed calls verify the host's certificate whatever the configuration says** (decision 225). The two
   calls that reach the host (`ls-remote --symref`, the fetch) pass `http.sslVerify=true` and
   `http.<address>.sslVerify=true` and run without `GIT_SSL_NO_VERIFY`; a CA the person names (`http.sslCAInfo`)
   still works. A call that carries no credential has neither token variable in its environment. The cost: a machine
   whose git skips verification (a proxy that re-signs) fails the clone where a plain `git clone` works, and the
   refusal says so.
3. **A credentialed clone goes on only when git names the address itself for `origin`** (decision 228). Before any
   call carries the credential, the daemon asks git, with no credential, for the URL it will use for `origin`
   (`ls-remote --get-url origin`, which reaches no host); it goes on only when that URL is byte for byte the address
   and the address holds no `=` (which `-c` would split a key at). A `url.<base>.insteadOf` rule or another
   `remote.origin.url` from the person's files therefore refuses the clone: the design gives a credential through no
   rewrite. The URL git names is compared and dropped: it never reaches a command line, a log, an error or a
   message. A clone with no credential skips the question: no secret can be misdirected, and the person's own setup
   (a rewrite to ssh runs their ssh) applies, as the `clone_refused` sentence without a holder says.
4. **Only https, on every call that holds the token.** A person's `remote.origin.vcs` makes git run
   `git-remote-<name>` in place of its https transport, with the token variable in its environment, while `ls-remote
   --get-url` still names the address; `-c protocol.allow=never` is outranked by the person's own
   `protocol.<name>.allow = always`. Run on both gits of this machine, `GIT_ALLOW_PROTOCOL=https` in the environment
   stops the program and keeps https. So every call the clone builds with a credential runs with
   `GIT_ALLOW_PROTOCOL=https` and nothing else in that list, set by the daemon after it cleaned the inherited
   environment, beside `protocol.http.allow=never`, which already refuses plain http (also after a redirect). A call
   `clone_command` builds with no credential runs without the variable (an inherited one is removed). Any other path that gives git a host's
   token (a container's clone, a push, a fetch) must carry the same variable and the same `get-url` check (not yet
   so for B4's container clone and push: plan 4).
5. **`clone_refused` names a plugin's sign-in in the app's words** (S10, decision 220). With a holder, the clause
   after "it needs a sign-in that can read the repository." is `<plugin> on this runtime: <its sign-in row's
   message>.`; a row with no message reads its own state's words in lower case (`signed in`, `signed out`,
   `refused`, `another sign-in`, `cannot tell`, `not checked`, from `sign_in_words`), and only with no row at all
   does it say `signed in`. A holder that is off, not ready, has no `git` secret, or whose secret did not resolve
   reads the sentence without a holder, which is then true: no plugin gave a sign-in, and git used this machine's own
   setup.
6. **Four lines of `clone_failed` are the daemon's own, not git's.** The table above says `<line>` is git's last
   line or the time-out; with a sign-in given, these are also written, each as `The clone of <identity> failed:
   <line>.`:
   - `this computer's git configuration changes the address git would use (a url.…insteadOf rule or another
     remote.origin.url), so the host's sign-in is not used for it; narrow that rule, then try again`
   - ``the address holds an `=`, so the host's sign-in is not used for it``
   - `git could not say which address it would use for origin` (git's question about the address failed)
   - `the host's certificate could not be checked, and a git set to skip verification (a proxy that re-signs) is not
     honoured for a clone with a sign-in`

   The app shows these as they are.

7. **The take-back removes only what the clone made** (plan 2b's whole-plan review, I1, and its fix round). It runs
   under `repos_lock`, after the stored repositories are read. When the topmost folder the clone made, or the folder
   it was given, is or holds a stored repository's folder, nothing is removed and the code is answered [ruling W7];
   a clone's folder inside a stored git repository's folder is taken back. Otherwise, for a folder that was missing:
   the clone's own folder whole, then each folder above it that the clone made, up to the topmost, one at a time and
   only while it is empty, stopping at the first that is not (another clone, or a person, put something there). For
   a folder that was there empty: everything the clone put in it, never following a link out of it. Not yet guarded
   (plan 4): a link that another program of the same user puts in place of a folder the clone made, while the clone
   runs, sends the removal of the clone's own folder through it.

8. **A finished clone is refused while a sandboxed folder agent holds its git folders** (the merge of `main` into
   this branch). At the registration (step 7), under `repos_lock` and then the agents' creation lock, held through
   the insert, a clone is refused with `sandbox_folder_refused` (409) while an open agent in a sandbox that works in a
   folder has a folder that holds, or lies inside, the clone's git folder, its hooks folder or its own folder; the
   sentence is the one for adding a repository with source control: `An agent in a sandbox works in a folder that
   holds, or lies inside, a folder this repository's git runs from (its git folder, its hooks folder or its own
   folder). Close that agent before adding the repository with source control.` When those folders cannot be read,
   the same code carries `This repository's git folder could not be read, so it could not be checked against the
   agents in a sandbox. Check the repository, or close those agents first.` Either way the clone is then taken back,
   as item 7 says. "The folder" table above checks only the clone's path, before anything is made; this check is
   the registration's, made once the repository exists, as adding an existing git repository makes it.

## Corrections from plan 3 (2026-12-09)

Plan 3 (`docs/superpowers/plans/2026-12-09-github-as-a-host.md`) found this design wrong or silent in these places;
its Decisions hold, and plan 4 reads them before this text:

1. **The compare address's branch rule is the filler's, not the plugin's** (plan 3, Decision 7). GitHub's role
   declares the template `https://github.com/{path}/compare/{base}...{head}?expand=1`; no plugin code fills it, and at
   plan 3 the daemon reads it nowhere (`HostHolder` has no `compare` member; B4's `compare_url`,
   `crates/server/src/service/containers.rs`, still builds `github.com`'s address itself). Whatever fills `{base}` and
   `{head}`, the daemon from plan 4 on, fills neither with a branch that has a `/`-separated part that is empty, `.` or
   `..` (plan 1's branch rule: such a part would climb the address once it is parsed), besides percent-encoding each
   but `A-Za-z0-9-._~/`. `http::find` does not apply: it is for the plugin's reads, and the filled address is a link
   the app opens, not a read. "Corrections from plan 1", item 1, says so.
2. **GitHub's clone address, exactly** (plan 3, Decision 3; "GitHub as the first host", "The clone address"). The
   repository sync keeps GitHub's `clone_url` only when it is the exact prefix `https://github.com/`, then the
   record's configured `owner/name` equal but for ASCII case, then one `.git`; anything else (another repository or
   host, a user, a port, a query, a fragment, plain `http`, an ssh form, a value that is not a string) is left out.
   The value is kept as GitHub wrote it, not rebuilt from the setting, so a clone's `origin`, and so the compare
   page's `{path}`, take GitHub's own spelling. Every kept value is one `clone_source` takes, and `remote_identity`
   reads it as the record's `repository` value.
3. **H2's rule has no code yet** ("The role `clone_url` (H2)"). At plan 3, nothing under `crates/` reads the role:
   the clone takes `clone_from` as the request gives it. "A record's value is used only when it is an address the
   clone takes and `remote_identity` reads it as the record's own `repository` value" is checked where
   `Clone to <runtime>…` is offered and sent, plan 4's, for every host plugin's record, an installed one's included:
   GitHub's plugin keeps only such values, but the daemon trusts no plugin's record. `remote_identity` and
   `clone_source` are in `crates/server`, which the app does not link, so plan 4 decides whether the check is a
   daemon answer or a function in `crates/core`.
4. **The field's place** ("GitHub as the first host", the sample manifest). The sample writes the `clone_url` field
   after the actions, under "The repository resource gains"; there TOML would join it to the last `[[resources]]`,
   `pull_request`. It is declared in the `repository` resource, after `pushed_at`.
5. **A changed declaration** ("Compatibility", silent). The new field changes the `repository` resource's
   declaration, so at the first start of a build with it the daemon rebuilds that resource's stored values and lists
   it again from the start: one request per configured repository (at most 50), nothing lost. Until then a stored
   repository record has no `clone_url`. The other three resources are untouched.
6. **R-H6 and the holder of `github.com`** ("Real runs this part needs", silent). R-H6 runs on a daemon built from
   the branch, from a commit whose full check passed, before the commit that adds GitHub's `[provides.host]`; if it
   is ever run after it, GitHub is turned off in the scratch home before the clone. The scratch home is never given
   GitHub's settings or a `token`, `gh` is never on the daemon's `PATH` for the run (shown by a lookup under the run's
   exact environment), and the anonymous pre-check on the same address must exit 0 immediately before the clone. The
   record keeps the daemon's `a clone started` line with `sign_in=false`. A run with GitHub on and configured is
   R-H3, on the owner's word, never R-H6.

"GitHub stays at contract 2" ("Compatibility") is "Corrections from fix-list 28", item 3: GitHub declares contract 3,
and plan 3 keeps it.

## Corrections from plan 4 (2026-12-09)

Plan 4 is two plans: 4a (`docs/superpowers/plans/2026-12-09-hosts-in-the-app.md`), built before B4's app plan is on
`main`, and 4b, the agent bar's button and the guides, built after it. They found this design wrong or silent in
these places. What follows is what they build; their Decisions hold, and plan 4b reads them before this text:

1. **The guard on B4's scripts** ("Where this part meets B4 (H7)", the bullet "The scope inside B4's containers",
   "A3's plan 4 rewrites no script"; and "Corrections from plan 2b", item 4, its last sentence). Plan 4a's Task 5
   rewrites the guard lines of B4's two scripts, and nothing else of them:
   - **Every clone and push** runs with `GIT_ALLOW_PROTOCOL=https` on that one git command and
     `-c protocol.http.allow=never`. Both clones name their remote `origin` themselves (`--origin origin`), so a
     configured default remote name cannot take the clone to its own address.
   - **With a token, before the command:** an address holding `=` is refused.
   - **The clone** goes on only when `git ls-remote --get-url <address>` prints the address byte for byte, and when
     the configuration names no `remote.origin.url` and no `remote.origin.pushurl` (a configured `origin` adds its own
     addresses to the one the clone makes).
   - **The push** adds the address as a remote named `sa-push` in its fresh bare repository. It goes on only when
     `git remote get-url --all sa-push` and `git remote get-url --push --all sa-push` each print exactly that one
     line, and pushes to `sa-push` by name: a `pushInsteadOf` is unseen by `ls-remote --get-url`, and a remote of
     the global configuration under the same name adds its own addresses.
   - **With a token, on the command:** `http.sslVerify=true` and `http.<address>.sslVerify=true`,
     `core.hooksPath=/dev/null`, and `GIT_SSL_NO_VERIFY` unset.
   - **Every other call** of both scripts (the push's `mktemp` and its clean-up included) has the token's two
     variables unset.
   - **A refusal** is one of these lines, inside B4's `The clone of the repository failed: <line>.` and `The push to
     origin failed: <line>.`: `the address holds an =, so the token is not given to it`, `git could not say which
     address it would use`, `the image's git configuration changes the address git would use, so the token is not
     given to it`, `git would clone from another address than the remote's`, `git would push to another address than
     the remote's`.
   - **The boundary, and the class.** These calls read only the image's configuration and, for the push, a fresh
     bare repository's own. The setup and the push mount the work volume alone, and the agent writes none of it before
     them, so no check-then-call race is open to the agent. The checks catch the common settings that would steer the
     clone or the push: an `insteadOf` or `pushInsteadOf`, a configured `origin` or push remote, a default remote name,
     a `vcs`. **The image's whole git configuration is the person's own** (its CA and proxy, its conditional includes,
     a hook it defines by name, which still runs on git 2.54 and later past `core.hooksPath`), as their host git's
     is: a configuration that redirects in another way (a conditional include keyed to the clone's folder) is the
     person's choice in their own image. Whatever it does, git's helper gives the token only to the exact host it is
     keyed to; a hook of the image's own runs with the token in its environment, as anything in the person's image
     may. Its list of helpers is emptied and the helper is set for `https://<that host>` alone, so a redirect to
     another host is given no token. The built image holds no git configuration. A further configuration key found to
     steer the clone or the push is a fix-list item, not a change of this design, unless it gives the token to another host.
2. **Where a container's token comes from** ("Where this part meets B4 (H7)", the bullet "The credential (call 14)";
   "Calls made for the owner", 14). With `[container_git]`'s `host` (B4's, decided after this design),
   `[container_git]` wins for its own host only. Plan 4a asks the plugin holding the remote's host when
   `[container_git]` gives nothing for that host (no table, or a token for another host). A `[container_git]` token
   for the remote's host that does not resolve still refuses (`agent_env_unresolved`) and the plugin is not asked.
   The plugin is asked only for a host name it could hold (no port), and the helper is keyed to that name.
3. **`delivery_credential_missing`'s sentences** (H7, the same bullet; "Every sentence the daemon writes (new)", its
   last row). Plan 4a writes them so:
   - **With a holder on** (a plugin holding the host, turned on, whose role has `git`): the sentence as written,
     followed by ` <why>.`. For a holder that is not ready, `why` is its own state's sentence, `<plugin> cannot run
     now: <its status's sentence>`. For a ready holder whose secret did not resolve, it is `<plugin>'s sign-in on this
     runtime: <its sign-in row's message>` (its row's state's words with no message; left out with no row).
   - **With no holder on:** the sentence as written.
   - **With `[container_git]`'s token for another host and no sign-in given:** B4's host hint follows (` [container_git]'s
     token is given only to its host (github.com unless the table names another).`).
   - **For a remote whose host is not a full host name (a port, no dot, a `.` or `-` at either end, or a character other
     than a-z, 0-9, `.` and `-`):** `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as
     git.example.com, with no port.`, followed by B4's host hint when `[container_git]`'s token is for another host.
4. **"Already here"** ("The app (H9)", "A record of shape `repository`": "`GET /v1/repos/match` for its `repository`
   value gives no repository"). That route needs a branch. Plan 4a's app reads its hosts list (`GET /v1/repos/hosts`),
   whose identities the same two functions make; while the list is not known, the clone is not offered.
5. **Where "Also given to git for …" shows** ("The app (H9)", "Settings, Plugins and Secrets"; H1, "Where the secret
   goes, said"). The app has no Plugins section: plan 4a draws the line on the secret's row in Settings, Secrets, and
   shows a plugin's `git_hosts` nowhere.
6. **The wire** ("Compatibility", the bullet "Protocol": "plan 4 none"). Plan 4a adds `offers_draft` to
   `PullRequestDraft` (the bound action declares the input `draft`, so the form offers it), on the one raise of plans
   2a to 4; it changes `DeliverAnswer`'s doc, so the schema's hash changes too.
7. **H2's home** ("Corrections from plan 3", item 3, "plan 4 decides whether the check is a daemon answer or a
   function in `crates/core`"). A function in core: plan 4a moves `remote_identity` and the clone address's check to
   `smithagents_core::hosts`, the daemon re-exporting them. The app applies H2 where the clone is offered and again
   when it is sent, to an ASCII address only, comparing by ASCII case folding.
8. **`not_delivered`** (H4, the draft's table, "a container agent has a `delivery`"). Plan 4a asks it of container
   agents only, not of every agent whose work is not on this computer (`works_on_host()`, which plan 2a's "For later
   plans" offered): a Docker Sandboxes worktree agent has no Deliver.
9. **When the app reads the hosts** ("A repository's host (H3)", "the app reads the route when it connects, after it
   adds a repository or turns source control on or off, and on `plugin_updated`"). Plan 4a's app reads on a
   `plugin_updated` of a plugin that provides `host` only (the event follows every sync of every resource) and on a
   plugins load, and a snapshot reads nothing (the connect that follows it does). One read at a time, at most one
   start every 2 s, each waiting 20 s.
10. **The agent's button** (plan 4b's) ("The app (H9)", "An agent (the chat header)"; H7, the bullet "The app": "after a
    delivery, beside `Open compare page`, the notice offers `Open pull request…`"). The chat's header is the web page.
    B4's app draws a native bar above the chat, which is both that header and the delivery's notice. Plan 4b puts
    `Open pull request…` there as one button, left of Deliver, for every agent offered one (a container agent once
    delivered). A refused draft is a notification, as the bar's other refusals are; there is no notice line. An agent
    whose intent is not loaded yet is not offered one (plan 4a's rule).
11. **The clone's sentences in the app** ("The app (H9)", "Settings, Source repositories": "A refusal shows its
    sentence"). Plan 4a shows the clone's six refusals as the daemon writes them, never with a first letter changed.
    `Clone to <runtime>…`'s dialog closes when Clone is pressed with a folder the app takes. The clone then runs in the
    Record panel; its outcome is a notification (`Cloned <identity> into <path>.`, or `Could not clone the
    repository` over the refusal).
12. **Real runs** ("Real runs this part needs"). R-H1 and R-H3 gate the joint merge; R-H2 and R-H5 gate nothing.
    R-H1 gains a step: the holder signed out, to see `host_signed_out`. Plan 4a rewrites B4's container scripts, so
    B4's own hands-on clone and Deliver is folded into R-H4 and made once, after the joint merge, with one Deliver by
    `[container_git]` and one by the plugin's sign-in. Its image half is done: the agent image's git (2.47.3) answers
    both address questions. R-H4 gates the joint merge only if B4's own real runs exist by then; else it is owed.
13. **The split** ("Suggested split into plans", item 4). Plan 4 is 4a (Tasks 1 to 7, 8a, 8b, 9, 10 and 11a:
    everything but what changes B4's app plan's own files) and 4b (the agent bar's button, the guides, B4's app texts).
    4b is drafted against `main` once B4's app plan is on it. All of 2a to 4b merge together.

