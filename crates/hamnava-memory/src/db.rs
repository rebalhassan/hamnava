//! Opens the `SQLCipher`-encrypted `memory.db` connection.
use std::path::Path;

use rusqlite::Connection;

use crate::error::MemoryError;

/// Opens (creating if absent) the `SQLCipher` database at `path`, keyed
/// with `key_hex` (a 64-character hex string — the raw 256-bit key, not
/// a passphrase; see [`crate::secrets`]).
///
/// # Errors
/// Returns `MemoryError::Io` if `path`'s parent directory doesn't exist
/// and can't be created, or `MemoryError::Sqlite` if the file cannot be
/// opened or the `PRAGMA key` statement fails.
pub fn open_encrypted(path: &Path, key_hex: &str) -> Result<Connection, MemoryError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(MemoryError::Io)?;
    }
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "key", format!("x'{key_hex}'"))?;
    // Required for edges/episode_nodes ON DELETE CASCADE to take effect —
    // SQLite disables foreign keys by default per-connection.
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(conn)
}

/// Like [`open_encrypted`], but if the file exists and `key_hex` cannot
/// decrypt it, renames it to `<name>.unreadable-<unix seconds>` and opens
/// a fresh database in its place.
///
/// The file only gets into that state when the key that encrypted it is
/// gone from the keychain, so its contents are already unreachable;
/// renaming rather than deleting keeps it in case that key turns up.
///
/// # Errors
/// As [`open_encrypted`], plus `MemoryError::Io` if the unreadable file
/// cannot be renamed.
///
/// # Examples
/// ```
/// let dir = tempfile::tempdir().unwrap();
/// let path = dir.path().join("memory.db");
/// let conn = hamnava_memory::db::open_encrypted_or_set_aside(&path, &"a".repeat(64)).unwrap();
/// conn.execute_batch("CREATE TABLE t (x INTEGER);").unwrap();
/// ```
pub fn open_encrypted_or_set_aside(path: &Path, key_hex: &str) -> Result<Connection, MemoryError> {
    let conn = open_encrypted(path, key_hex)?;
    match conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(())) {
        Err(rusqlite::Error::SqliteFailure(err, _))
            if err.code == rusqlite::ErrorCode::NotADatabase =>
        {
            drop(conn);
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs());
            let mut aside = path.as_os_str().to_owned();
            aside.push(format!(".unreadable-{stamp}"));
            std::fs::rename(path, &aside).map_err(MemoryError::Io)?;
            tracing::warn!(
                set_aside = %std::path::Path::new(&aside).display(),
                "memory database could not be decrypted with the stored key; \
                 set it aside and started a fresh one"
            );
            open_encrypted(path, key_hex)
        }
        _ => Ok(conn),
    }
}
