CREATE TABLE run_usage (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    agent_id TEXT,
    intent_id TEXT,
    ended_at TEXT NOT NULL,
    input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cache_creation_tokens INTEGER NOT NULL,
    cache_read_tokens INTEGER NOT NULL,
    cost_usd REAL
);
CREATE INDEX run_usage_ended_at ON run_usage (ended_at);

CREATE TABLE plan_windows (
    window TEXT PRIMARY KEY NOT NULL,
    status TEXT NOT NULL,
    utilization REAL,
    resets_at TEXT,
    seen_at TEXT NOT NULL
);
