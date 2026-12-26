//! Applies numbered, forward-only migrations against `memory.db`.
//!
//! Uses `rusqlite_migration` over `PRAGMA user_version`. Embeddings are a
//! `BLOB` column on `nodes`/`episodes`, not `sqlite-vec` virtual tables.
//!
//! R1 baseline (Task 1, pre-`fastembed` wiring into the desktop binary):
//! `cargo build --release -p hamnava` produced `target/release/hamnava`
//! at 24,300,792 bytes (~23.2 MiB) on 2026-09-23, with `hamnava-memory`
//! (and its `fastembed`/`ort` dependency) a workspace member but not yet
//! a dependency of `hamnava-core` or the desktop app.
//!
//! R1 delta (Task 17, `hamnava-memory` now wired into `hamnava-core`
//! and the desktop app end-to-end): the same release build now produces
//! `target/release/hamnava` at 55,842,232 bytes (~53.25 MiB), a delta
//! of 31,541,440 bytes (~30.08 MiB) over the baseline. This is under
//! NFR-14's 60 MB cap either way it's read (MB or MiB), but only by
//! ~4-7 MB of headroom — not a comfortable margin for further growth
//! (e.g. M6's agent-mode dependencies). R1's risk did not materialize
//! to the point of needing a contingency (dynamic-linking ONNX Runtime,
//! swapping the embedding path, or renegotiating NFR-14 with the
//! owner), but the headroom is thin enough that the next milestone
//! adding a binary-size-relevant dependency should re-measure before
//! assuming it still fits.
use rusqlite::Connection;
use rusqlite_migration::{Migrations, M};

use crate::error::MemoryError;

fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(include_str!("migrations/0001_init.sql")),
        M::up(include_str!("migrations/0002_agent_ledger.sql")),
        M::up(include_str!("migrations/0003_agent_ledger_rule_head.sql")),
        M::up(include_str!("migrations/0004_agent_workers.sql")),
    ])
}

/// Concrete `SchemaMigrator`.
///
/// Takes the connection per call rather than storing it on `self`,
/// because `rusqlite::Connection` is `!Sync` and the interface file's
/// `SchemaMigrator: Send + Sync` bound must hold for the trait object
/// itself, not for a connection captured inside it.
pub struct SqliteSchemaMigrator;

impl SqliteSchemaMigrator {
    /// Reads the current `PRAGMA user_version`.
    ///
    /// # Errors
    /// `MemoryError::Sqlite` if `PRAGMA user_version` cannot be read.
    pub fn current_version(&self, conn: &Connection) -> Result<u32, MemoryError> {
        let v: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        Ok(v)
    }

    /// Runs every migration newer than the current `user_version`, then
    /// records each newly-applied version into `schema_version` for
    /// introspection. Idempotent: running twice in a row is a no-op the
    /// second time.
    ///
    /// # Errors
    /// `MemoryError::Sqlite` if any migration statement fails; the
    /// transaction is rolled back by `rusqlite_migration` and
    /// `user_version` is left unchanged, so a retry re-applies cleanly.
    pub fn migrate_to_latest(&self, conn: &mut Connection) -> Result<u32, MemoryError> {
        let before = self.current_version(conn)?;
        migrations().to_latest(conn)?;
        let after = self.current_version(conn)?;

        let now_ms = now_unix_ms();
        for v in (before + 1)..=after {
            conn.execute(
                "INSERT OR IGNORE INTO schema_version (version, applied_at) VALUES (?1, ?2)",
                rusqlite::params![v, now_ms],
            )?;
        }
        Ok(after)
    }
}

#[allow(clippy::cast_possible_truncation)] // unix-ms timestamp, not security-relevant
fn now_unix_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
