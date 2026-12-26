-- 0002_agent_ledger.sql — schema only. M5 (this milestone) owns the
-- migrations; M6's hamnava-agent crate only writes rows into this table.
--
-- Hash chaining (SEC-33) is computed in Rust
-- (hash = SHA256(prev_hash || tool || args_json || decision || outcome || at)),
-- not in SQL — SQLite has no native SHA256 -- the chain must already be
-- independently re-walkable by an offline verifier (FR-57 export path).

CREATE TABLE IF NOT EXISTS agent_ledger (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id      TEXT NOT NULL,
    seq         INTEGER NOT NULL,
    at          INTEGER NOT NULL,
    tool        TEXT NOT NULL,
    args_json   TEXT NOT NULL,
    decision    TEXT NOT NULL CHECK (decision IN ('auto', 'confirm', 'blocked')),
    outcome     TEXT,               -- filled in post-execution
    prev_hash   BLOB NOT NULL,
    hash        BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_agent_ledger_run ON agent_ledger(run_id, seq);
