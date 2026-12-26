//! Query functions backing the Inspector window's list/search/delete
//! commands (`inspector.json`'s capability surface, built in M2).
use rusqlite::Connection;

use crate::error::MemoryError;
use crate::types::{Node, NodeKind};

fn row_to_node(row: &rusqlite::Row<'_>) -> rusqlite::Result<Node> {
    Ok(Node {
        id: row.get(0)?,
        kind: NodeKind::from_sql(&row.get::<_, String>(1)?).unwrap_or(NodeKind::Fact),
        name: row.get(2)?,
        attrs: serde_json::from_str(&row.get::<_, String>(3)?)
            .unwrap_or_else(|_| serde_json::json!({})),
        salience: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
        pinned: row.get::<_, i64>(7)? != 0,
        source: row.get(8)?,
    })
}

const NODE_COLUMNS: &str =
    "id, kind, name, attrs, salience, created_at, updated_at, pinned, source";

/// Converts a `usize` limit/offset into the `i64` `SQLite` expects,
/// saturating rather than panicking or wrapping on an implausibly large
/// value (`checked_*`/`saturating_*` per this crate's arithmetic rule).
fn as_i64_saturating(v: usize) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// Lists nodes newest-first, for the Inspector window's browse view.
///
/// # Errors
/// `MemoryError::Sqlite` on any query failure.
pub fn list_nodes(
    conn: &Connection,
    limit: usize,
    offset: usize,
) -> Result<Vec<Node>, MemoryError> {
    let sql =
        format!("SELECT {NODE_COLUMNS} FROM nodes ORDER BY created_at DESC LIMIT ?1 OFFSET ?2");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        rusqlite::params![as_i64_saturating(limit), as_i64_saturating(offset)],
        row_to_node,
    )?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// Substring search over `name`/`body`, case-insensitive.
///
/// Relies on `SQLite`'s default `LIKE` collation for ASCII — sufficient
/// for MVP English-language facts; not wrapped in `LOWER()` since the
/// schema has no `COLLATE NOCASE` requirement from the design doc. This
/// is the Inspector's browse/search path — it deliberately does not use
/// embedding similarity, which is `MemoryRetriever`'s job for prompt
/// assembly, not a human scanning their own memory graph.
///
/// # Errors
/// `MemoryError::Sqlite` on any query failure.
pub fn search_nodes(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> Result<Vec<Node>, MemoryError> {
    let sql = format!(
        "SELECT {NODE_COLUMNS} FROM nodes WHERE name LIKE ?1 OR body LIKE ?1 ORDER BY created_at DESC LIMIT ?2"
    );
    let pattern = format!("%{query}%");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        rusqlite::params![pattern, as_i64_saturating(limit)],
        row_to_node,
    )?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// Deletes a node by id. `edges` and `episode_nodes` rows referencing it
/// cascade via the `ON DELETE CASCADE` foreign keys from migration 0001
/// (FR-46) — no manual cleanup needed here.
///
/// # Errors
/// `MemoryError::Sqlite` on any query failure.
pub fn delete_node(conn: &Connection, id: &str) -> Result<(), MemoryError> {
    conn.execute("DELETE FROM nodes WHERE id = ?1", [id])?;
    Ok(())
}
