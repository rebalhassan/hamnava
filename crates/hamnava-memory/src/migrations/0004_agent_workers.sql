-- Background workers: one row per worker run, and the messages sent to it.
-- A worker's actions are in agent_ledger under its own run_id; this table
-- records who started it, what it was asked, and how it ended.
CREATE TABLE agent_workers (
    run_id        TEXT PRIMARY KEY,
    parent_run_id TEXT NOT NULL,
    name          TEXT NOT NULL,
    brief         TEXT NOT NULL,
    status        TEXT NOT NULL,
    report_json   TEXT,
    created_at    INTEGER NOT NULL,
    ended_at      INTEGER
);

CREATE INDEX agent_workers_created_at ON agent_workers (created_at);

CREATE TABLE agent_worker_messages (
    run_id TEXT NOT NULL,
    seq    INTEGER NOT NULL,
    text   TEXT NOT NULL,
    at     INTEGER NOT NULL,
    PRIMARY KEY (run_id, seq)
);
