# Sandboxes

An agent in a sandbox runs inside a tool that limits what it can reach.

## Docker Sandboxes

An agent can run in a Docker sandbox on macOS.

SmithAgents asks sbx to remove the key after each turn and sbx then stops using it; sbx's own list keeps the key's name,
also after the sandbox is removed; SmithAgents cannot clear that entry or tell whether sbx keeps a value under it.

## Agents that work in a folder

An agent in a sandbox that works in a plain folder can change everything in that folder.

If the folder holds a repository's git folder (the `.git` inside it), or the folder its hooks are kept in, the agent can
change that repository's hooks and settings. SmithAgents refuses to make such an agent while a repository with source
control uses that folder, and, while such an agent is open, refuses to give a repository source control, to add one of
its worktrees, or to make a worktree agent in a repository that uses a folder the agent holds.

Closing the agent lifts those refusals, and what it wrote stays. An agent in a sandbox that works in a folder holding a
repository's git folder can change that repository's hooks and settings; after you close it, check them before you turn
source control on there or add one of its worktrees.
