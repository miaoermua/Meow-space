PRAGMA foreign_keys = ON;

-- 0003_task_system.sql — persistent background task records.
--
-- Task records are independent from assets/blobs (engineering plan rule:
-- task/待办/冲突 have separate lifecycles). Execution state lives here so a
-- restart can recover: rows left in `running` after a crash are re-queued.

CREATE TABLE tasks (
    id            TEXT PRIMARY KEY,
    kind          TEXT NOT NULL,
    payload_json  TEXT NOT NULL DEFAULT '{}',
    status        TEXT NOT NULL CHECK (status IN ('queued','running','succeeded','failed','cancelled')),
    priority      INTEGER NOT NULL DEFAULT 0 CHECK (priority >= 0),
    attempts      INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts  INTEGER NOT NULL DEFAULT 3 CHECK (max_attempts >= 1),
    progress      REAL NOT NULL DEFAULT 0 CHECK (progress >= 0 AND progress <= 1),
    last_error    TEXT,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    started_at    TEXT,
    finished_at   TEXT
);

CREATE INDEX idx_tasks_status_priority ON tasks(status, priority DESC, created_at);
