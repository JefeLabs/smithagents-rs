-- An agent's program, for its whole life; every agent made before this is
-- a Claude Code agent. An intent's program: NULL is the default program of
-- the daemon that starts it.
ALTER TABLE agents ADD COLUMN program TEXT NOT NULL DEFAULT 'claude_code';
ALTER TABLE intents ADD COLUMN program TEXT;
