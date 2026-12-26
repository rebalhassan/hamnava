-- 0001_init.sql — forward-only, idempotent (CREATE ... IF NOT EXISTS
-- throughout, per the project's migration rules: a crash mid-migration
-- must be safe to re-run).

CREATE TABLE IF NOT EXISTS nodes (
    id              TEXT PRIMARY KEY,
    kind            TEXT NOT NULL CHECK (kind IN
                        ('Person','Application','Project','Preference',
                         'Fact','Task','Resource','Procedure')),
    name            TEXT NOT NULL,
    body            TEXT NOT NULL DEFAULT '',
    attrs           TEXT NOT NULL DEFAULT '{}',      -- JSON, validated at Rust layer
    salience        REAL NOT NULL DEFAULT 0.5,
    confidence      REAL NOT NULL DEFAULT 1.0,
    embedding       BLOB,                             -- 1536 bytes, little-endian f32x384; NULL until embedded
    tentative       INTEGER NOT NULL DEFAULT 0,
    pinned          INTEGER NOT NULL DEFAULT 0,
    source          TEXT NOT NULL,                    -- e.g. 'extractor:claude-haiku-4-5', 'import', 'user-manual'
    created_at      INTEGER NOT NULL,                 -- unix ms
    updated_at      INTEGER NOT NULL,
    last_accessed_at INTEGER NOT NULL,
    access_count    INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS edges (
    id          TEXT PRIMARY KEY,
    src         TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    dst         TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL CHECK (kind IN
                    ('USES','WORKS_ON','PREFERS','KNOWS','RELATED_TO',
                     'PART_OF','MENTIONED_IN','DEPENDS_ON','LEARNED_FROM')),
    weight      REAL NOT NULL DEFAULT 1.0,
    attrs       TEXT NOT NULL DEFAULT '{}',
    created_at  INTEGER NOT NULL,
    provenance  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_edges_src ON edges(src);
CREATE INDEX IF NOT EXISTS idx_edges_dst ON edges(dst);

CREATE TABLE IF NOT EXISTS episodes (
    id           TEXT PRIMARY KEY,
    started_at   INTEGER NOT NULL,
    ended_at     INTEGER,
    transcript   TEXT,                -- NULL unless memory.keep_transcripts=true
    summary      TEXT,
    embedding    BLOB,                -- same BLOB layout as nodes.embedding
    provider     TEXT,
    token_count  INTEGER,
    app_context  TEXT,
    mode         TEXT NOT NULL CHECK (mode IN ('talk','agent'))
);

CREATE TABLE IF NOT EXISTS episode_nodes (
    episode_id  TEXT NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    node_id     TEXT NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    PRIMARY KEY (episode_id, node_id)
);

CREATE TABLE IF NOT EXISTS audit (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    ts               INTEGER NOT NULL,
    action           TEXT NOT NULL,   -- 'candidate_rejected_imperative' | 'candidate_dropped_low_confidence' | 'node_deleted' | ...
    target           TEXT,            -- node/edge id, if applicable
    details_redacted TEXT NOT NULL DEFAULT ''
);

-- Table-level record of applied migrations, kept alongside
-- rusqlite_migration's own PRAGMA user_version bookkeeping so the
-- inspector/support tooling can show "when was each migration applied"
-- without needing to inspect PRAGMA state.
CREATE TABLE IF NOT EXISTS schema_version (
    version     INTEGER PRIMARY KEY,
    applied_at  INTEGER NOT NULL
);
