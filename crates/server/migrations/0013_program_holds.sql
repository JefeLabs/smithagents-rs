-- The program of a run's usage: every run recorded before this is Claude Code's.
ALTER TABLE run_usage ADD COLUMN program TEXT NOT NULL DEFAULT 'claude_code';

-- A plan window is one program's: the key is (program, window).
CREATE TABLE plan_windows_by_program (
    program TEXT NOT NULL,
    window TEXT NOT NULL,
    status TEXT NOT NULL,
    utilization REAL,
    resets_at TEXT,
    seen_at TEXT NOT NULL,
    PRIMARY KEY (program, window)
);
INSERT INTO plan_windows_by_program (program, window, status, utilization, resets_at, seen_at)
    SELECT 'claude_code', window, status, utilization, resets_at, seen_at
    FROM plan_windows ORDER BY seen_at, rowid;
DROP TABLE plan_windows;
ALTER TABLE plan_windows_by_program RENAME TO plan_windows;

-- A program that keeps refusing. No row: not held.
CREATE TABLE program_holds (
    program TEXT PRIMARY KEY NOT NULL,
    reason TEXT NOT NULL,
    since TEXT NOT NULL,
    until TEXT,
    backoff_mins INTEGER NOT NULL,
    probing INTEGER NOT NULL DEFAULT 0,
    under TEXT
);
