-- An agent's isolation, for its whole life: an agent made before this one
-- that works in place (no branch) is a folder agent, every other one a
-- worktree agent. Its last delivery, as JSON; NULL until it delivers.
ALTER TABLE agents ADD COLUMN isolation TEXT NOT NULL DEFAULT 'worktree';
UPDATE agents SET isolation = 'folder' WHERE branch = '';
ALTER TABLE agents ADD COLUMN delivery_json TEXT;
