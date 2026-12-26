//! A memory database written by an earlier release must keep opening.
use hamnava_memory::{db::open_encrypted, migrations::SqliteSchemaMigrator};

/// Written with `SQLCipher` 4.5.3, the version every release up to 0.1.1 shipped.
const WRITTEN_BY_4_5_3: &[u8] = include_bytes!("fixtures/memory-sqlcipher-4.5.3.bin");

#[test]
fn a_database_from_an_earlier_release_still_opens_and_can_be_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("memory.db");
    std::fs::write(&path, WRITTEN_BY_4_5_3).expect("copy fixture");

    let mut conn = open_encrypted(&path, &"a".repeat(64)).expect("open");
    let version = SqliteSchemaMigrator
        .migrate_to_latest(&mut conn)
        .expect("migrate");
    assert!(version >= 4);
    let name = |conn: &rusqlite::Connection| -> String {
        conn.query_row("SELECT name FROM nodes WHERE id = 'n1'", [], |row| {
            row.get(0)
        })
        .expect("read the old row")
    };
    assert_eq!(name(&conn), "Prefers tea");

    conn.execute(
        "UPDATE nodes SET name = 'Prefers coffee' WHERE id = 'n1'",
        [],
    )
    .expect("write");
    drop(conn);
    let conn = open_encrypted(&path, &"a".repeat(64)).expect("reopen");
    assert_eq!(name(&conn), "Prefers coffee");
}
