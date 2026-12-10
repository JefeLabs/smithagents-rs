# Isolation

**Isolation** is where an agent's files live while it works, and what it can reach from there. Each agent has one isolation for its whole life: its folder, a worktree or a container. A runtime's daemon makes the choice when it starts the agent, from the runtime's default and from what you pick in New agent.

Contents: [folder, worktree or container](#folder-worktree-or-container), [choosing](#choosing), [what a container can and cannot touch](#what-a-container-can-and-cannot-touch), [finding Docker](#finding-docker), [the image](#the-image), [the sign-in](#the-sign-in), [delivering](#delivering), [closing](#closing), [limits](#limits), [volumes](#volumes), [going back to an older version](#going-back-to-an-older-version), [sandboxes](#sandboxes), [manual check before release](#manual-check-before-release-for-testers).

## Folder, worktree or container

- **A folder.** A repository without source control has no other way: its agent works in the repository's folder.
- **A worktree.** A repository with source control gives each agent a folder of its own under this runtime's home, on a branch of its own. The agent can read and write anything the daemon's user can.
- **A container.** The daemon runs the agent in Docker, on a clone of the repository kept in volumes of its own. The help line under the choice in Settings says it this way: "A worktree is a folder of its own under this runtime's home. A container runs the agent in Docker on a clone of the repository: it can touch nothing on this computer, starts from what the remote has (not from work here that is not pushed), and delivers a branch for a pull request. Repositories without source control always work in their folder."

An agent in a container is never a runtime. The runtime is the daemon that runs it, on this computer or on another one, and the container is one of the ways that daemon keeps an agent apart.

## Choosing

**Settings → Agent defaults → Isolation** sets the runtime's default for new agents: **Worktree** (first, and the default) or **Container**. A repository without source control has only its folder, whatever the default says.

The first container agent on a runtime starts there:

1. Choose **Container** under Isolation. Until then the group says "Docker is checked only once Container is chosen or an agent runs in a container."
2. Press **Check**. The line says whether Docker can be used ([finding Docker](#finding-docker)).
3. If the image is not built, press **Build image** ([the image](#the-image)).

From then on **New agent** offers the other isolation as a second entry for each repository that has source control: `<name> in a worktree` while the default is Container, and `<name> in a container` while the default is Worktree and a container agent is open. So a runtime set back to Worktree keeps offering containers while one is open, once Docker has been checked (**Check** under Isolation). An intent started from a branch of this computer (a base branch, or feedback) always gets a worktree.

A choice made in Settings applies to agents made after it; an agent already running keeps its own. The default belongs to the runtime: each runtime's daemon keeps its own, and a runtime set to Container does not change another one.

## What a container can and cannot touch

- **Nothing of this computer's folders is mounted.** The container starts from what the remote has: it clones the repository's remote, so work that was not pushed and branches that exist only here are not in it.
- It runs as a user named `agent` (uid 1000), with no capabilities, no new privileges, the engine's default network, at most 512 processes, and the memory and CPUs set under Isolation ([limits](#limits)).
- It can use the network and the sign-in it is given ([the sign-in](#the-sign-in)). It is given no push token: [delivering](#delivering) is done by the daemon, in a short container of its own.
- Its work lives in two volumes of Docker's ([volumes](#volumes)), not in a folder of this computer. SmithAgents shows no path for it.

## Finding Docker

The daemon looks for docker in the folders of its own PATH, then in /opt/homebrew/bin, /usr/local/bin, ~/.local/bin and ~/.docker/bin. On Linux, docker in /usr/bin is found when /usr/bin is on the daemon's PATH. On a Mac, Docker Desktop's docker is found where it links it, in /usr/local/bin or ~/.docker/bin. A docker anywhere else is found only when the daemon is started by hand with --docker-bin and its path.

SmithAgents asks Docker nothing until Container is chosen or an agent runs in a container, and it never installs Docker. **Check** under Isolation asks it, and the line says:

| State | The line |
| --- | --- |
| Ready | `Docker 27.3.1 is ready.` (with the version Docker reports) |
| Not installed | `Docker is not installed. SmithAgents does not install it: get it from docker.com or your system's package manager, then press Check.` |
| Installed, not running | `Docker is installed but not running. Start it, then press Check.` |
| Too old | `Docker 19.3.0 is older than SmithAgents needs (20.10 or later).` |
| A file that cannot run | `The Docker program --docker-bin gives (/path/to/docker) is not a file that can be run. Start the daemon with another --docker-bin.` |
| Looking up is switched off | `Containers do not run here: this daemon was started with SMITHAGENTS_NO_ENGINE_LOOKUP=1 and no --docker-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_ENGINE_LOOKUP=0 to use containers.` |

Other lines the group can show: `Docker has not been checked yet. Press Check.` (Docker is wanted and has not been asked), and `Docker's state could not be read from this runtime.` (the daemon did not answer; **Check** tries again). With Docker not ready, the group shows no image row, so there is no **Build image**. **New agent** still offers a container: choosing it while Docker cannot be used ends with the daemon's sentence in the notice "Could not create the agent". The entry `<name> in a worktree` stays usable under a Container default.

## The image

A container runs from an image on the runtime. **Build image** builds `smithagents-agent:1` on the runtime, after you confirm ("Build the agent image? It downloads about a gigabyte and takes a few minutes. Nothing is installed on this computer."):

- The daemon sends a Dockerfile to Docker: a Debian slim base pinned by its digest, `git`, `curl` and `ca-certificates`, a fixed release of mise checked against its SHA-256, and Claude Code installed through mise's own package.
- It takes a few minutes and about a gigabyte. Nothing is installed on this computer: the image lives in Docker.
- The row says `Building smithagents-agent:1…` while it runs, with no button, and `smithagents-agent:1 is built.` after. A build runs at most 30 minutes, and one at a time. A daemon with no app connected keeps running while it builds.
- The daemon never pulls an image and never builds one by itself: it builds when you press **Build image**, and only while Docker is wanted.
- A failed build shows the last line Docker printed, as `The image build failed: …` (`The image build failed, and Docker said nothing about why.` when it printed none; `The image build did not end within 30 minutes.` when it ran out of time), and the row offers **Build image** again. It is not tried again until you press it.

**Use my own image** names an image that is on the runtime already: the daemon never fetches it. Its help line says: "It must hold git and claude, a user named agent (uid 1000) and the folders /work and /home/agent." The field takes **Save**, and empty means SmithAgents' own. While one is named, the row says `<name> is on this runtime.` or that it is not, and offers no **Build image**.

## The sign-in

A container cannot use a folder or a machine's login: nothing of this computer is in it. Its Claude Code signs in with a token that the daemon gives it for each turn: put `CLAUDE_CODE_OAUTH_TOKEN` in `[agent_env]` of `secrets.toml` ([the agent's environment](plugins.md#the-agents-environment)). `claude setup-token` prints one; make one for this use. An agent can print the token it is given, so a token made for it, not your everyday login, is the one to give.

## Delivering

A container agent cannot push: it holds no push token. **Deliver changes**, in the bar above the agent's chat, has the daemon push in a short container of its own, with the token of `[container_git]` in `secrets.toml` for its host, else the sign-in of the plugin that serves the remote's host on this runtime ([hosts](hosts.md#delivering-a-container-agent)):

```toml
[container_git]
token = { env = "GITHUB_TOKEN" }   # a pointer, as [agent_env]'s are
user = "x-access-token"            # the default
host = "github.com"                # the default: the one host the token is offered to
```

- The token is a pointer, as the variables of `[agent_env]` are ([the pointers](plugins.md#the-agents-environment)), never a value. The agent never holds it, and Settings shows it among the secrets as "Delivering from containers", with no way to change it there: edit `secrets.toml`.
- Deliver changes pushes **commits** only. Changes that were not committed are not pushed, and the bar says `Some changes are not committed, so they were not pushed.`
- A push says `Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d.` (the commit and the branch named after the agent). When the plugin that serves the remote's host declares a compare page (GitHub's does, for github.com), the bar then offers **Open compare page**. Once the agent is delivered, **Open pull request…**, left of **Deliver changes**, opens a pull request through that plugin when it opens pull requests: from what was last delivered, once you approve the request it plans ([opening a pull request](hosts.md#opening-a-pull-request)).
- A repository whose remote is not an https address (an ssh remote, for one), or that has no remote, is refused when the container agent is created, and again at Deliver. Deliver changes also needs a token for the remote's host: `[container_git]`'s, which is given only to its `host` (a token there that does not resolve is refused, and no plugin is asked), else, for a host that is a full host name, the sign-in of the plugin that serves it. With neither, it says `Delivering needs a token for <host>: add [container_git] with a token to secrets.toml.`, or, when the plugin that holds that host is turned on and gives git its sign-in, `Delivering needs a token for <host>. Sign in to <plugin> on this runtime, or add [container_git] with a token to secrets.toml.`, followed, when the plugin says, by why it gave none. With no `[container_git]` token for it, a remote whose host is not a full host name (a port, no dot, a `.` or `-` at either end, or a character other than a-z, 0-9, `.` and `-`) gets no plugin's sign-in, and is refused with `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.`; a remote with a port is always refused, since `[container_git]` cannot name a port. When a `[container_git]` token for another host was withheld, the refusal ends with ` [container_git]'s token is given only to its host (github.com unless the table names another).` The same token clones a private repository when the agent is made, and the clone and the push go on only when git names the remote's address itself ([where the sign-in goes](hosts.md#where-the-sign-in-goes-and-does-not)); a clone that fails for want of one says `The clone of the repository failed: <git's line>.`, then how to give a token, as Deliver changes does.
- **Deliver changes** is offered only while the agent is idle or done.
- What the image's own git configuration can and cannot do with the token is in [the boundary](hosts.md#where-the-sign-in-goes-and-does-not)'s words: git's helper gives the token only to the exact host, and a hook of the image's own runs with the token in its environment.

## Closing

Closing a container agent removes its two volumes. If it holds work that was not delivered, the daemon asks first, and the app asks again, in a second question that says what would be lost. Only **Close and discard** closes it anyway; **Cancel** keeps the agent. Deliver it first to keep its work.

## Limits

Each container gets at most the memory and the CPUs under Isolation (4096 MB and 2 CPUs unless changed). A container agent counts as a running agent for **Agents working at once** ([limits](limits.md#agents-in-containers)). On Docker Desktop the machine's memory and CPU readings do not see inside its virtual machine, so these caps are what holds a container there.

## Volumes

Each container agent has two Docker volumes: `sa-<id12>-work` (at `/work`) and `sa-<id12>-home` (at `/home/agent`), labelled `smithagents.home` and `smithagents.agent`. `<id12>` is the first 12 hex digits of the agent's id, without dashes. The daemon removes an agent's two when the agent closes. A volume of no agent the daemon knows is kept: the daemon never removes it.

To find them by hand:

```sh
docker volume ls --filter label=smithagents.agent \
  --format '{{.Name}} {{.Label "smithagents.agent"}} {{.Label "smithagents.home"}}'
```

This lists each volume with its agent's id and its home's label. The agents a runtime knows are the `id` column of the `agents` table in its home's `smithagents.db`:

```sh
sqlite3 /path/to/home/smithagents.db 'select id from agents'
```

Run it on a copy of the database, or with the daemon stopped. A volume whose agent is not among them belongs to no agent. The home label is the first 16 hex digits of the SHA-256 of the home's full path, so the volumes of a scratch home and of the everyday one are told apart:

```sh
printf %s "$(realpath /path/to/home)" | shasum -a 256 | cut -c1-16
docker volume ls --filter label=smithagents.home=<those 16 digits>
```

To remove an agent's two:

```sh
docker volume rm sa-<id12>-work sa-<id12>-home
```

Restoring an older copy of the state database leaves the volumes of the agents made since then; they are found and removed the same way.

## Going back to an older version

A daemon from before containers cannot be given this version's files without care:

- It refuses a state database that has run this version's migration. Copy `smithagents.db` before upgrading, and put the copy back to go back.
- It refuses a `secrets.toml` that holds `[container_git]` (`[container_git] is not a plugin id`). Remove the table first.

## Sandboxes

An agent in a container takes no sandbox: its container keeps it apart.

## Manual check before release (for testers)

No automated test runs Docker, an agent program or the network. After a build, with `SMITHAGENTS_HOME` set to a scratch directory (`/path/to/scratch`) and Docker installed, check:

1. Settings, Isolation: choose Container, press Check: `Docker <version> is ready.`, with Docker Desktop's `docker` found through `/usr/local/bin` or `~/.docker/bin` and no setting. Quit Docker and press Check: `Docker is installed but not running. Start it, then press Check.`
2. Press Build image and confirm: `Building smithagents-agent:1…`, then `smithagents-agent:1 is built.` Then `docker run --rm smithagents-agent:1 claude --version` and `docker run --rm smithagents-agent:1 git --version` print their versions, and `docker run --rm --user 1000:1000 smithagents-agent:1 sh -c 'id -u; stat -c %u /work /home/agent'` prints `1000` three times. Once on an Apple silicon Mac and once on an x86-64 machine.
3. With `CLAUDE_CODE_OAUTH_TOKEN` in `[agent_env]`, New agent, `<repository>` (Container is the default since check 1), one small message: the reply streams in; a second message continues the same conversation.
4. With a scratch repository of your own on github.com and a `[container_git]` token that may push to it: make a commit through the agent, press Deliver changes: `Delivered <7 hex> to origin as agent/<name>-<8 hex>.`; Open compare page opens the compare page; the remote has that branch and nothing else changed. Then, with GitHub's plugin signed in and listing that repository, Open pull request… beside Deliver changes opens the form, whose first line ends `It opens from what was last delivered, <7 hex>, not from commits made since.`; Review plan… shows the request, and Approve opens the pull request. Once more with no `[container_git]` and GitHub's plugin signed in: the agent is made, delivers with that sign-in, and its pull request opens.
5. Quit the daemon during a turn: at its next start, `docker ps -a --filter label=smithagents.agent` lists nothing. Do the same by stopping a turn from the app.
6. Give containers 512 MB and ask for a task that needs more: the turn ends with `The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept.`
7. Remove an idle container agent's `sa-<id12>-work` by hand and send it a message: `The work of this agent's container is gone: its volume was removed outside SmithAgents. Close the agent.`
8. Close a container agent with a commit that was not delivered: the second question appears; Cancel keeps the agent; Close and discard closes it and `docker volume ls --filter label=smithagents.agent` no longer lists its two volumes.
9. Make a Workspace whose runtime is this computer with Agent isolation Container: once it connects, Settings, Isolation shows Container, and app-workspaces.json no longer holds the key.
