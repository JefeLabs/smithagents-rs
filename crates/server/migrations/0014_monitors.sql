-- A person's monitors, each monitor's state and the alerts. spec_json is a NewMonitor;
-- alert_json is the Alert as the API shows it. The other columns are the queries'.
CREATE TABLE monitors (
    id         TEXT PRIMARY KEY NOT NULL,
    spec_json  TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
-- One row per monitor that has been enabled, muted or evaluated: a plugin's (by its
-- <plugin>:<id>) and a person's alike. enabled_at is when it was last turned on; the
-- daemon does not read it yet, the app may show it ("on since"). seen_at is renewed by
-- every save and, for every monitor the daemon still knows, by the purge.
CREATE TABLE monitor_state (
    monitor_id   TEXT PRIMARY KEY NOT NULL,
    enabled      INTEGER NOT NULL,
    enabled_at   TEXT,
    muted        INTEGER NOT NULL DEFAULT 0,
    muted_until  TEXT,
    state        TEXT NOT NULL,
    state_since  TEXT,
    stale        INTEGER NOT NULL DEFAULT 0,
    notes_json   TEXT NOT NULL DEFAULT '[]',
    evaluated_at TEXT,
    seen_at      TEXT NOT NULL
);
CREATE TABLE alerts (
    id           TEXT PRIMARY KEY NOT NULL,
    monitor_id   TEXT NOT NULL,
    record_key   TEXT NOT NULL,        -- the record's address, or '' for a count monitor
    phase        TEXT NOT NULL,        -- pending, open or recovered
    level        TEXT NOT NULL,
    since        TEXT NOT NULL,        -- when the condition was first seen
    opened_at    TEXT,
    recovered_at TEXT,
    muted        INTEGER NOT NULL DEFAULT 0,
    muted_until  TEXT,
    notified_at  TEXT,
    alert_json   TEXT NOT NULL
);
-- At most one live alert per monitor and record.
CREATE UNIQUE INDEX alerts_live ON alerts (monitor_id, record_key) WHERE phase IN ('pending', 'open');
CREATE INDEX alerts_phase   ON alerts (phase, opened_at, id);
CREATE INDEX alerts_monitor ON alerts (monitor_id, phase, since);
