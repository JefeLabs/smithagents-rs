-- An agent's sandbox, for its whole life, as JSON (the wire's AgentSandbox);
-- NULL for an agent that has none, which is every agent made before this.
-- The record a sandbox tool kept of each turn of a sandboxed agent follows.
ALTER TABLE agents ADD COLUMN sandbox_json TEXT;
CREATE TABLE sandbox_records (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id TEXT NOT NULL REFERENCES agents(id),
    message_id TEXT NOT NULL,      -- the message that started the turn
    provider TEXT NOT NULL,        -- strands_box | docker_sandboxes
    started_at TEXT NOT NULL,
    ended_at TEXT NOT NULL,
    state TEXT NOT NULL,           -- read | unreadable
    summary_json TEXT NOT NULL,
    entries_json TEXT NOT NULL,    -- masked, at most 5,000 entries
    totals_json TEXT               -- Docker Sandboxes: its running totals after the turn
);
CREATE INDEX sandbox_records_agent ON sandbox_records (agent_id, id);
CREATE INDEX sandbox_records_ended_at ON sandbox_records (ended_at);
