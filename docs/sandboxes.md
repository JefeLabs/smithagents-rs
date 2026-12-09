# Sandboxes

An agent in a sandbox runs inside a tool that limits what it can reach.

## Agents that work in a folder

An agent in a sandbox that works in a plain folder can change everything in that folder.

If the folder holds a repository's git folder (the `.git` inside it), the agent can change that repository's hooks and
settings. SmithAgents refuses to make such an agent while a repository with source control uses that git folder, and
refuses to give a repository source control, or to add one of its worktrees, while such an agent is open.

Closing the agent lifts those refusals, and what it wrote stays. An agent in a sandbox that works in a folder holding a
repository's git folder can change that repository's hooks and settings; after you close it, check them before you turn
source control on there or add one of its worktrees.
