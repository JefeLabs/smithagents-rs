-- Runs of plugin actions. run_json is the whole record (what the API shows,
-- the inputs and what is sent); the other columns are kept for the queries,
-- each written from the record at every save (`open` from ActionRun::is_open).
CREATE TABLE action_runs (
    id              TEXT PRIMARY KEY NOT NULL,
    batch_id        TEXT NOT NULL,
    plugin_id       TEXT NOT NULL,
    action          TEXT NOT NULL,
    resource        TEXT,
    target          TEXT,
    state           TEXT NOT NULL,
    awaits_decision INTEGER NOT NULL,
    open            INTEGER NOT NULL,
    approved_at     TEXT,
    proposed_at     TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    run_json        TEXT NOT NULL
);
CREATE INDEX action_runs_order  ON action_runs (proposed_at, id);
CREATE INDEX action_runs_open   ON action_runs (open, proposed_at);
CREATE INDEX action_runs_plugin ON action_runs (plugin_id, proposed_at);
CREATE INDEX action_runs_record ON action_runs (plugin_id, resource, target, proposed_at);
CREATE INDEX action_runs_state  ON action_runs (state, proposed_at);
CREATE INDEX action_runs_batch  ON action_runs (batch_id);
