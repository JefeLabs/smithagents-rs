# Hosts

A **host** is a service that keeps git repositories and their pull requests. SmithAgents reads a repository's host from its `origin`, finds the plugin that serves it, and uses that plugin for three things: opening a pull request from an agent's branch, cloning a hosted repository, and giving git the plugin's sign-in. The daemon and the app know none of this from the service itself: they read what plugins declare.

Contents: [what a host is](#what-a-host-is), [what a host plugin declares](#what-a-host-plugin-declares), [which plugin holds a host](#which-plugin-holds-a-host), [a repository's host](#a-repositorys-host), [opening a pull request](#opening-a-pull-request), [cloning a hosted repository](#cloning-a-hosted-repository), [where the sign-in goes, and does not](#where-the-sign-in-goes-and-does-not), [delivering a container agent](#delivering-a-container-agent), [routes](#routes), [going back to an older version](#going-back-to-an-older-version), [not built yet](#not-built-yet), [manual check before release](#manual-check-before-release-for-testers).

## What a host is

- A host is a service that keeps git repositories and their pull requests. A plugin that declares `[provides.host]` serves it, and its work lives in its plugin: the requests to the service, its sign-in, its idea of a pull request.
- The daemon and the app read only what plugins declare, and name no service. A repository on a host no plugin serves still works as a git repository; it only has no pull request to open from SmithAgents and no sign-in to give git.
- GitHub's built-in plugin is the host of `github.com` ([the GitHub plugin](plugins.md#the-github-plugin)).

## What a host plugin declares

A plugin serves hosts with a `[provides.host]` table. This is GitHub's, from `plugins/github/plugin.toml`:

```toml
[provides.host]
hosts = ["github.com"]                                      # the git hosts this plugin serves
git = { secret = "token", user = "x-access-token" }         # optional: what git is given over HTTPS
pull_request = "open_pull_request"                          # optional: the action that opens one
compare = "https://github.com/{path}/compare/{base}...{head}?expand=1"   # optional: the compare page
```

- `hosts`: 1 to 8 host names, each a plain DNS name in lower case (the rule for the manifest's own `hosts`, [the manifest](plugins.md#the-manifest)), with no port, each once. A repository whose identity starts with `<host>/` is this plugin's when the plugin holds that host ([which plugin holds a host](#which-plugin-holds-a-host)).
- `git` (optional): `secret` is one of the manifest's `[[secrets]]` keys; `user` is 1 to 128 characters. git is given the secret's value as the password and `user` as the user name, over HTTPS, only for `https://<host>` of a host the plugin holds ([where the sign-in goes, and does not](#where-the-sign-in-goes-and-does-not)). Without `git`, the daemon gives git nothing of the plugin's.
- `pull_request` (optional): the id of one of the plugin's `[[actions]]`, which must be `effect = "remote"` and apply to one record of a resource of shape `repository`. Its inputs are these, and no other is required:

  | Key | Type | Required | What the daemon gives |
  | --- | --- | --- | --- |
  | `head` | `text` | yes | the branch to merge |
  | `base` | `text` | yes | the branch to merge into |
  | `title` | `text` | yes | one line |
  | `body` | `text`, multiline | no | the description |
  | `draft` | `bool` | no | open it as a draft; the form offers it only when the action declares it |
  | `closes` | `text` with `options_from` a resource of shape `ticket` | no | a stored ticket's id |

- `compare` (optional): the address of the page that compares two branches, starting `https://<one of hosts>/`, at most 512 characters. `{path}`, `{base}` and `{head}` are each filled in at most once; no other braces are allowed. The daemon fills `{path}` with the path of the repository's `origin` as it is written (its trailing `/` and one `.git` dropped), and `{base}` and `{head}` with the branch names, each percent-encoded but for `A-Za-z0-9-._~/`.

A manifest that breaks a rule is refused, and the plugin does not load. Each refusal has one sentence, which quotes nothing of the file:

| Rule | Sentence |
| --- | --- |
| `hosts` | `[provides.host] hosts must hold 1 to 8 host names such as git.example.com, in lower case, each once` |
| `git`'s secret | `[provides.host] git names a secret the plugin does not declare` |
| `git`'s user | `[provides.host] git user must be 1 to 128 characters with no control, hidden or white-space character and no colon` |
| `pull_request`'s action | `[provides.host] pull_request names an action the plugin does not declare` |
| `pull_request`'s shape | `[provides.host] pull_request must name a remote action on one record of a resource of shape repository, with the inputs head, base and title (text, required), body (multiline text), and optionally draft (bool) and closes (text, options_from a resource of shape ticket), and no other required input` |
| `compare` | `[provides.host] compare must be an https address on one of its hosts, at most 512 characters, with no control, hidden or white-space character, with {path}, {base} and {head} each at most once and no other braces` |

The role is a declaration only: it runs no command, and no function of the plugin contract changes. A plugin's status lists `host` in `provides`, and `git_hosts` names the hosts it holds that have a `git` key.

**The role `clone_url`.** A field of a resource of shape `repository` may have the role `clone_url` (type `text`): an address `git clone` takes over HTTPS for that repository. It is used only for the record's own repository ([cloning a hosted repository](#cloning-a-hosted-repository)); a record whose address names another repository, another host or a user is offered no clone.

**The id rule.** A host's repository records have the lower-case identity of the repository, `<host>/<path>`, as their id, and their `repository` value is that identity. The daemon finds a repository's record by that id and reads it as "not listed" when it is missing or when its `repository` value differs. No manifest check can see this rule: it is the plugin's to keep.

**An older daemon.** A daemon built before this role loads an installed plugin's `[provides.host]` with the note `manifest field "provides.host" is not known to this build, so it is ignored` and without the role, and a `clone_url` field with the note `resource "repository": field "clone_url" has the role "clone_url", which this build does not know, so it is ignored` ([loaded, and reported](plugins.md#the-manifest)). The plugin runs there as before, without its host.

## Which plugin holds a host

Which plugin holds each host is decided once, when the daemon starts, whatever each plugin's enabled state. The daemon walks the plugins in this order: the embedded plugins, then the built-in ones by id, then the installed ones by id. For each host, the first plugin whose role names it holds it. A later plugin that names the same host holds only the hosts no earlier one named, and its status says so:

`<host> is held by <name>, which declared it first; this plugin's [provides.host] is not honoured for it.`

(`<name>` is the holder's name.) Nothing is decided again when a plugin is turned on or off, and a built-in plugin's claim always wins over an installed one's.

**The case written out.** GitHub is turned off, and an installed plugin names `github.com`. The installed plugin is still not honoured for `github.com`, which stays GitHub's, and GitHub is off. Every repository on `github.com` then reads `plugin_off` ([a repository's host](#a-repositorys-host)) with `GitHub serves github.com and is turned off. Turn on GitHub to open pull requests and clone with its sign-in.` `Open pull request…` is not offered; a clone of a `github.com` address uses this machine's own git setup, with no sign-in from SmithAgents; and `Deliver changes` is given a token only by `[container_git]` ([delivering a container agent](#delivering-a-container-agent)).

In Settings → Secrets, the row of a secret a host's `git` names also says which hosts git is given it for: `Also given to git for <hosts>.` (the hosts joined with `, `).

## A repository's host

In Settings → Source repositories, each repository with source control has a line under it saying its host. It reads `<plugin name> · <identity>` when the host is ready (for example `GitHub · github.com/octo/alpha`), and otherwise the identity, when there is one, then ` · ` and the message. The words are the daemon's, cut to one line.

| State | When | Message |
| --- | --- | --- |
| `ready` | the plugin that holds the host is on and can run | none |
| `plugin_off` | the plugin that holds the host is turned off | `<plugin> serves <host> and is turned off. Turn on <plugin> to open pull requests and clone with its sign-in.` |
| `unavailable` | the plugin is on but cannot run (it needs setup or settings, or it failed) | `<plugin> cannot run now: <its status's sentence>` |
| `no_plugin` | no plugin holds the host | `No plugin serves <host>.` |
| `no_remote` | the repository has no `origin` that names a hosted repository | `This repository has no remote named origin on a host.`, or, when `origin` holds a character that is not shown, `This repository's remote named origin holds a character that is not shown, such as a zero-width space, so its host cannot be read. Set origin to its plain address, then try again.` |
| `unreadable` | `origin` could not be read in its time | `This repository's remote could not be read in time.` |

A repository's identity is its `origin` as the records name it: host and path in lower case, with no scheme, user, port or `.git`. A repository without source control has no line.

The app reads the hosts of a runtime when it connects, after a repository is added or its source control is switched, at a plugins load, and at an update of a plugin that provides `host`. One read runs at a time.

## Opening a pull request

**The button.** `Open pull request…` is in the bar above an agent's chat, left of `Deliver changes`. It is offered when the agent is open, has a branch and its intent is not a Feedback idea (an idea's pull request is opened from its intent); a container agent is offered it only once it is delivered; and its repository's host is `ready`, binds a pull request and lists the repository. An agent whose intent is not loaded yet is not offered one, since it may be an idea's.

**The press.** The press reads the draft from the daemon. A refusal, or no answer, is a notification titled `Could not open a pull request`. The button is off while any draft is read or while a `Deliver changes` of that agent runs, so the delivery the form names is not about to change; and `Deliver changes` is off while that agent's draft is read.

**The draft.** The draft is made of the agent's intent, never of the agent's chat or of a commit:

- `head` is the agent's branch. `base` is the intent's base branch, else the repository's default branch.
- `title` is the intent's title as one line, cut to 256 characters, else `Changes from <head>`.
- `body` is the intent's accepted criteria: `## Acceptance criteria`, a blank line and one `- <criterion>` line each, cut at the end of a line to fit 60 KiB. It is empty when there is no intent or none is accepted.
- `draft` is false. `offers_draft` says whether the host's action declares the input `draft`.
- `closes` is the ticket the intent was made from, when the action takes `closes`, the ticket is a record of the same plugin and it names this repository. Otherwise `null`.

**Its checks, in order.** The first that fails answers, each 409 but the first:

| Check | Code | Sentence |
| --- | --- | --- |
| the agent exists | `agent_not_found` (404) | |
| it has a branch | `no_branch` | `This agent works in its folder, with no branch, so there is nothing to open a pull request from.` |
| its intent is not a Feedback idea | `idea_pull_request` | `This agent prepared an idea. Open its pull request from its intent, with Open pull request, which pushes the idea's branch.` |
| a container agent has been delivered | `not_delivered` | `Deliver this agent's work first: a pull request is opened from a branch on the host.` |
| the repository's host is `ready` | `no_remote`, `remote_unreadable`, `no_host_plugin`, `host_plugin_off` or `host_unavailable` | the host's message ([a repository's host](#a-repositorys-host)) |
| the plugin binds `pull_request` | `host_opens_no_pull_requests` | `<plugin> serves <host> but opens no pull requests.` |
| the plugin's sign-in row, when it has one, is not `signed_out` or `refused` | `host_signed_out` | `<plugin> is not signed in on this runtime: <the row's message, else its state's words>` |
| the repository is listed by the plugin | `repository_not_listed` | `<identity> is not among the repositories <plugin> lists on this runtime. Check <plugin>'s settings, then try again.` |

**What it opens from.** A pull request is always opened from a branch that is on the host.

- A container agent's opens from what was last delivered, and the form's first line says so.
- A worktree agent's opens from its branch as it is on the host: push it first; commits not pushed are not in it. (`A worktree agent's pull request opens from its branch as it is on the host: push it first; commits not pushed are not in it.`)

**The form.** The form is titled `Open a pull request`.

- Its first line is `From <head> into <base> on <identity>. Nothing is sent until you approve the request <plugin name> plans.` For a delivered agent it goes on: `It opens from what was last delivered, <first 7 characters of its commit>, not from commits made since.`
- Its fields are `Title` (required), `Description`, `Into branch` (required), `Open as a draft` (only when the host's action declares it) and, when the draft has a ticket to close, `Close <reference> when it merges: <title>`, ticked.
- It has `Cancel` and `Review plan…`. Enter never presses `Review plan…`: only a click, or the space bar once the focus is on it, sends the request.
- A refusal of the start is said in the form, and the form stays open.
- Once `Review plan…` has sent the request, the form cannot be closed until the answer, the timeout (`The daemon did not answer in time. The runs may still have been started, and a local one may have run: look in Changes before you start this again.`) or a dropped connection: `Cancel` is off and Escape does nothing.

**What is approved.** `Review plan…` starts the plugin's action, which waits in Changes as every remote action does ([actions](plugins.md#actions)). The plugin's plan reads the branch on the host and names its commit (GitHub: `<head> is at <7> on GitHub now.`), and the owner approves what the sheet shows. A push to the branch between the proposal and the approval is a conflict, and nothing is sent.

**One at a time.** One pull request per repository waits for a decision at a time: a second start is refused with `pull_request_waiting`, `A pull request for <identity> is waiting for a decision or being sent in Changes. Approve or cancel it, or wait for it, then try again.`

**The start's refusals.** The start reads the request exactly, and refuses with `invalid_pull_request` (400) and one of two sentences, never quoting what was sent:

- `A pull request needs a title of 1 to 256 characters on one line, a description of at most 64 KiB and a branch to merge into.`
- `The title or the description holds a character that is not shown, such as a joiner or a variation selector in an emoji, so the request could not be shown as it would be sent. Remove it, then try again.`

The start also runs the draft's checks again. The repository must be one the plugin lists: for GitHub, a repository in its `repositories` setting.

## Cloning a hosted repository

A clone is made on a runtime, by that runtime's daemon, into a folder of that runtime, and added to its Source repositories as an existing git repository.

**From Settings.** The add form's fourth choice is `A clone of a hosted repository`. It asks for the folder and an `Address` (placeholder `https://git.example.com/team/alpha.git`), and says under it: `The repository's https address. It is cloned into the folder above, which must be missing or empty and outside SmithAgents' own folder. A plugin that serves the host gives its sign-in; a public repository needs none.` The button is `Clone`, and while it runs the form says `Cloning <identity>…`. The app waits 30 minutes or the command timeout, whichever is longer; the daemon gives the clone 10 minutes.

**From a repository's record.** A record of a repository in a host plugin's tools (the Repositories tool of GitHub, say) offers `Clone to <runtime>…` when its clone address is for its own repository and no repository of this runtime has its identity. The dialog is titled `Clone <identity>`, asks for `Folder on <runtime>` (`A folder that is missing or empty, outside SmithAgents' own folder. The repository is added to Source repositories.`) and has `Cancel` and `Clone`. The outcome is a notification, `Cloned <identity> into <path>.`, or one titled `Could not clone the repository`. The dialog has two sentences of its own:

- `Nothing was cloned: this record no longer offers the same clone. Close this and try again once it does.` when `Clone` is pressed after the record, or the hosts, stopped offering the same clone.
- `This box takes a folder on the runtime; the address comes from the record.` when an address is typed in its folder box.

**The address.** It must be an https address of a repository: no user, password, port, query or fragment, and a host name in the address's own spelling. Two refusals, both 400:

- `clone_not_https`: `SmithAgents clones over HTTPS: give the repository's https address.` (for an `http`, `ssh`, `git`, `git+ssh`, `ssh+git` or `file` address, or a scp-like one);
- `invalid_clone_source`: `Give the https address of the repository to clone, with no user name, password or port in it, such as https://git.example.com/team/alpha.git.`

**The folder.** It must be missing (the daemon makes it, and the folders above it) or empty. A folder that already is a stored repository is `repo_exists`; a folder that is, holds or lies inside another repository of the daemon, or the daemon's own home, is `repo_overlaps`; a folder that holds something is `folder_not_empty`; and a clone already running in that folder, or one inside or around it, is `clone_in_progress`: `A clone into this folder, or one inside or around it, is already running.`

**The steps, in order.** The daemon makes the clone in steps it checks, not with a single `git clone`:

1. `init`, with an empty template folder, so nothing is copied into the new repository, and with no credential. `origin` is set to the address.
2. The hooks check, inside the new repository: git is asked which hooks its configuration defines, before any call that holds a credential. With a credential, git is also asked which address it would use for `origin`, and the clone goes on only when that is the address itself ([where the sign-in goes, and does not](#where-the-sign-in-goes-and-does-not)).
3. `ls-remote --symref` of `origin` for its default branch.
4. The fetch.
5. The default branch, as `git clone` leaves it: the branch made from what the fetch brought, tracking it, `origin/HEAD` pointing at it, and `HEAD` last.
6. The checkout of the files of `HEAD`, with no hook that could run.
7. The registration of the repository.

`clone_hooks_would_run` (409) is the answer when this computer's git configuration defines a hook that would run during a clone and cannot be switched off: `This computer's git configuration defines hooks that would run during a clone and cannot be switched off. Clone the repository in a terminal, then add its folder as an existing git repository.`

**The take-back.** A clone that fails takes back what it made, and nothing else: the folders it made, or what it put in the empty folder it was given. It never removes a stored repository's folder, and it removes nothing it cannot show it made: a folder that no longer resolves to itself (a link was put in its place) is left. A daemon stopped during a clone leaves the folder as far as the clone got, and a retry into it answers `folder_not_empty`. No credential is on disk in any case: `.git/config` holds only `origin`.

**The refusals of the host.** Both are 502.

- `clone_refused` has two forms. With a sign-in given: `<host> refused the clone: it needs a sign-in that can read the repository. <plugin> on this runtime: <its row's message>.` (its state's words when it has no message, `signed in` when it has no row). With none: `<host> refused the clone: it needs a sign-in that can read the repository, and no plugin on this runtime gives one for <host>, so git used this machine's own setup.`
- `clone_failed` is `The clone of <identity> failed: <git's last line>.`, followed for a line that says "not found" by ` The repository may not exist, or it needs a sign-in that can read it.` Four lines of the daemon's own stand in for git's, when a clone with a sign-in is stopped for one of these reasons:
  - ``this computer's git configuration changes the address git would use (a url.…insteadOf rule or another remote.origin.url), so the host's sign-in is not used for it; narrow that rule, then try again``
  - ``the address holds an `=`, so the host's sign-in is not used for it``
  - ``git could not say which address it would use for origin``
  - ``the host's certificate could not be checked, and a git set to skip verification (a proxy that re-signs) is not honoured for a clone with a sign-in``

A clone that does not end in its time is `clone_failed` with the line `it did not finish in 10 minutes`.

## Where the sign-in goes, and does not

**Where it goes.** A held host's role `git` secret is resolved at each use, never kept, and given to git only for `https://<host>` of a host that plugin holds, as the user the role names. The person's own credential helpers are emptied for that command, so none of them is asked or told to store anything. It is never written to a file or to `.git/config`. Settings → Secrets says so on the secret's row: `Also given to git for <hosts>.`

**When it is withheld.** git is given the credential only when:

- git names the address itself for `origin` (no `insteadOf` rule or other address changes it) and the address holds no `=`, which a configuration key could not carry;
- the transport is https alone (no plain http, not even after a redirect, and no other transport);
- the host's certificate is checked, whatever git is set to: a git set to skip verification is not honoured for a call with a sign-in;
- hooks are off for the call.

A host whose plugin is turned off, cannot run, or has a secret that does not resolve is given no sign-in: git then uses this machine's own setup.

**The residuals.** Two things this does not stop: another program of the same user can read a running git's environment, and a hook defined only through a `gitdir:` include can run in `init`, which holds no credential.

**Then the container's clone and push.** A container agent's clone, when the agent is made, and the push of `Deliver changes` run as the container scripts in `crates/server/src/engine/container.rs` (`SETUP_SCRIPT` and `PUSH_SCRIPT`) say. Their guards:

- every clone and the push run with https alone (`GIT_ALLOW_PROTOCOL=https` on that one command, `protocol.http.allow=never`), and both clones name their remote `origin` themselves;
- with a token: the host's certificate checked (`GIT_SSL_NO_VERIFY` unset, `http.sslVerify=true`), no hook of the image's own hook folder (`core.hooksPath=/dev/null`), and an address holding `=` refused;
- with a token, the clone goes on only when `git ls-remote --get-url` names the address byte for byte and the configuration names no `remote.origin.url` or `remote.origin.pushurl` (a clone with no token, of a public repository, makes neither check);
- the push adds the address as a remote of its own, `sa-push`, and goes on only when git names that one address for its fetch and for its push;
- every other call runs without the token's variables.

The five refusal lines, as the scripts print them, each inside `The clone of the repository failed: <line>.` or `The push to origin failed: <line>.`:

- `the address holds an =, so the token is not given to it`
- `git could not say which address it would use`
- `the image's git configuration changes the address git would use, so the token is not given to it`
- `git would clone from another address than the remote's`
- `git would push to another address than the remote's`

**The boundary.** The image's whole git configuration is the person's own (its CA and proxy, its conditional includes, a hook it defines by name, any setting that redirects the clone or the push past the checks), as they own their host git's. A hook defined by name there still runs on git 2.54 and later, past core.hooksPath. Whatever it does, git's helper gives the token only to the exact host it is keyed to; a hook of the image's own runs with the token in its environment, as anything in the person's image may. The built image holds no git configuration.

## Delivering a container agent

A container agent holds no push token; `Deliver changes` has the daemon push in a short container of its own ([delivering](isolation.md#delivering)). The token for that push comes from one of two places:

- `[container_git]` in `secrets.toml` wins for its own `host`.
- Otherwise, for a remote whose host is a full host name, the sign-in of the plugin that holds that host, given to the one-shot container by name.

The same source serves the container's clone when the agent is made.

**The refusals of `Deliver changes`** when there is no token (all in `crates/server/src/service/containers.rs`; `HOST_HINT` is not re-exported from `service`, so this guide names the file):

- `delivery_needs_token`: `Delivering needs a token for <host>.` when the plugin that holds the host is turned on and gives git its sign-in, followed by ` Sign in to <plugin> on this runtime, or add [container_git] with a token to secrets.toml.` and, when the plugin says why it gave none, a space, its words and a full stop. When no plugin gives git its sign-in, the sentence is `Delivering needs a token for <host>: add [container_git] with a token to secrets.toml.`
- `DELIVERY_HOST_NOT_PLAIN`: `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.` It is the answer for a remote whose host is not a full host name (a port, no dot, a `.` or `-` at either end, or a character other than a-z, 0-9, `.` and `-`) when `[container_git]` gives no token for it. A `[container_git]` whose `host` names that very host, `gitserver` say, gives its token there; a remote with a port is always refused, since `[container_git]` cannot name a port.
- `HOST_HINT`, which follows either when a `[container_git]` token for another host was withheld: ` [container_git]'s token is given only to its host (github.com unless the table names another).`

**A container agent made with no token** whose clone fails (a private repository) is told `The clone of the repository failed: <git's line>.`, followed, as the refusal of `Deliver changes` is, by how to give a token (` Sign in to <plugin> on this runtime, or add [container_git] with a token to secrets.toml.` and, when the plugin says, why it gave none, when the plugin that holds the host is turned on and gives git its sign-in) and by `HOST_HINT` when a `[container_git]` token for another host was withheld. These come from `clone_refused` and `sign_in_clause` in the same file.

**The compare page.** After a delivery, the bar offers `Open compare page` when the plugin that holds the remote's host declares a compare address: the one its role gives, filled in for the delivered branch (`compare_url`, whatever that plugin's state). With none, the button is not offered.

**A pull request after a delivery.** Once an agent is delivered, `Open pull request…` is offered beside `Deliver changes`. It opens from what was last delivered ([opening a pull request](#opening-a-pull-request)): commits made in the container since are not in it, and the form says so.

## Routes

Every route needs the daemon's token, as the others do ([the API](plugins.md#the-api)).

**`GET /v1/repos/hosts`** answers one entry for each repository with source control, in the order `GET /v1/repos` lists them (a folder without source control has none). Its `origin` is read as bounded as the other routes that read it, and nothing is fetched; the answer comes within 15 seconds. It holds identities and sentences, never an address or a path.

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

`identity` is `null` for `no_remote` and `unreadable`. `plugin_id` and `plugin_name` are the holder's for `ready`, `plugin_off` and `unavailable`. `pull_requests` says whether the holder's role binds `pull_request`, and `listed` whether its record of the repository is stored; both are false unless `ready`. The states and their messages are [a repository's host](#a-repositorys-host).

**`GET /v1/agents/{id}/pull-request`** answers the draft, and changes nothing. Its refusals are the checks of [opening a pull request](#opening-a-pull-request): 404 `agent_not_found`, and 409 for the rest.

```json
{ "agent_id": "2c4e9a10-7b3d-4f1e-9d62-5a8c0e1f3b47",
  "repository": "github.com/octo/alpha", "plugin_id": "github", "plugin_name": "GitHub",
  "head": "agent/mercury-1a2b3c4d", "base": "main",
  "title": "Parser reads an empty file",
  "body": "## Acceptance criteria\n\n- An empty file reads as no records.\n- The error names the file.\n",
  "draft": false, "offers_draft": true,
  "closes": { "id": "github.com/octo/alpha#7", "reference": "#7", "title": "Parser crashes on an empty file" } }
```

**`POST /v1/agents/{id}/pull-request`** asks the host's plugin to plan the pull request as the person left it, after the same checks, run again. A member it does not know is refused.

```json
{ "title": "Parser reads an empty file",
  "body": "## Acceptance criteria\n\n- An empty file reads as no records.\n",
  "base": "main", "draft": false, "closes": true }
```

`title` is 1 to 256 characters with no line break; `body` at most 65,536 bytes (absent: empty); `base` a branch name git takes, not starting with `-`, at most 1,024 bytes; `draft` and `closes` default to false, and `closes: true` uses the draft's `closes` (with none it is refused). It answers the batch of runs it started (`{"id", "runs"}`, as [the API](plugins.md#the-api)'s runs do): the run is `proposed`, waiting for a decision in Changes. Its refusals are the draft's, then 409 `pull_request_waiting` and 400 `invalid_pull_request` with one of the two sentences above.

**`POST /v1/repos`** with `"source_control": "clone"` and `clone_from` clones a hosted repository and adds it:

```json
{ "path": "/path/to/alpha", "source_control": "clone",
  "clone_from": "https://git.example.com/octo/alpha.git" }
```

It answers the repository, as every add does. `clone_from` is taken only with the choice `clone` (any other choice with it is 400 `bad_request`). Its refusals are [cloning a hosted repository](#cloning-a-hosted-repository)'s: 400 `clone_not_https` and `invalid_clone_source`, 409 `clone_in_progress`, `clone_hooks_would_run`, `repo_exists`, `repo_overlaps` and `folder_not_empty`, 502 `clone_refused` and `clone_failed`, and the add's own (`no_default_branch`, `git_not_installed`).

## Going back to an older version

- Nothing new is stored, so there is no migration, and a state database that has run this version opens in an older one.
- An older daemon loads an installed plugin's `[provides.host]` with a note and without the role, and a `clone_url` field as a role it does not know ([what a host plugin declares](#what-a-host-plugin-declares)). It has none of the routes above.
- A repository cloned stays a plain git repository: its folder holds no credential and nothing of SmithAgents'.

## Not built yet

- Pushing a worktree agent's branch from the app: a worktree agent's branch is pushed by hand (or by the agent) before `Open pull request…`.
- Feedback's issues and its idea's pull request through the host role: Feedback still uses `gh`.
- A pull request from a fork, or into another repository.
- Merging, reviewing or labelling a pull request.
- A clone over SSH, or from a host with a port.
- Choosing a repository's host by hand: it is always read from `origin`.
- GitHub Enterprise.

## Manual check before release (for testers)

No automated test reaches a host. After a build, with `SMITHAGENTS_HOME` set to a scratch directory (`/path/to/scratch`) and a scratch repository of your own on github.com listed in GitHub's `repositories`, check:

1. **A pull request from a worktree agent.** Push its branch by hand.
   - The host line reads `GitHub · github.com/<you>/<repository>`.
   - `Open pull request…` opens the form. `Review plan…` shows the plan with the branch's commit. Approve, and the pull request on GitHub has the title, description, draft flag and `Closes #<n>` the sheet showed.
   - On a branch with no new commit, GitHub's refusal is shown.
   - With GitHub signed out, two outcomes are possible; note which one you see. Right after the sign-out, before GitHub's next sync, the press shows `Could not open a pull request` with `GitHub is not signed in on this runtime: …`. After that sync, the host line reads `github.com/<you>/<repository> · GitHub cannot run now: …` and `Open pull request…` is not drawn.
2. **A new issue** from the Issues tool.
3. **A clone of the repository, made private,** from its record (`Clone to <runtime>…`) into `/path/to/scratch/alpha`.
   - `Cloned … into ….`
   - `.git/config` holds no credential, and `origin` is the record's clone address.
   - Then again with GitHub turned off: refused, failed, or made by this machine's own git setup. Say which.
4. **A container agent** on the private repository, with no `[container_git]` and GitHub signed in.
   - It is made, `Deliver changes` delivers, and `Open compare page` opens GitHub's compare page.
   - `Open pull request…` opens the form, whose first line ends with the last-delivered note.
   - Once more with `[container_git]`.
5. **A remote runtime** with its own GitHub sign-in: a clone and a pull request there go through that runtime's daemon.
