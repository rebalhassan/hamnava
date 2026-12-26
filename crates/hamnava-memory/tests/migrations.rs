use hamnava_memory::db::open_encrypted;

#[test]
fn opens_a_fresh_encrypted_db_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("memory.db");
    let key = "a".repeat(64);

    let conn = open_encrypted(&path, &key).expect("open");
    // A trivial write proves the connection is usable, not just constructed.
    conn.execute_batch("CREATE TABLE t (x INTEGER);")
        .expect("create table");
}

#[test]
fn wrong_key_on_reopen_is_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("memory.db");
    let key_a = "a".repeat(64);
    let key_b = "b".repeat(64);

    {
        let conn = open_encrypted(&path, &key_a).expect("open with key a");
        conn.execute_batch("CREATE TABLE t (x INTEGER);")
            .expect("create table");
    }

    let reopened = open_encrypted(&path, &key_b).expect("connection object opens");
    let result = reopened.execute_batch("SELECT * FROM t;");
    assert!(
        result.is_err(),
        "wrong key must not be able to read the schema"
    );
}

use hamnava_memory::migrations::SqliteSchemaMigrator;

fn fresh_conn() -> (tempfile::TempDir, rusqlite::Connection) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("memory.db");
    let conn = open_encrypted(&path, &"a".repeat(64)).expect("open");
    (dir, conn)
}

#[test]
fn migrate_to_latest_creates_all_tables_and_reaches_version_4() {
    let (_dir, mut conn) = fresh_conn();
    let migrator = SqliteSchemaMigrator;

    let version = migrator.migrate_to_latest(&mut conn).expect("migrate");
    assert_eq!(version, 4);

    for table in [
        "nodes",
        "edges",
        "episodes",
        "episode_nodes",
        "audit",
        "schema_version",
        "agent_ledger",
        "agent_ledger_head",
    ] {
        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap_or(0);
        assert_eq!(count, 1, "expected table `{table}` to exist");
    }
}

#[test]
fn migrate_to_latest_is_idempotent() {
    let (_dir, mut conn) = fresh_conn();
    let migrator = SqliteSchemaMigrator;

    let first = migrator.migrate_to_latest(&mut conn).expect("first run");
    let second = migrator.migrate_to_latest(&mut conn).expect("second run");
    assert_eq!(first, second);

    let row_count: i64 = conn
        .query_row("SELECT count(*) FROM schema_version", [], |r| r.get(0))
        .expect("count rows");
    assert_eq!(
        row_count, 4,
        "re-running must not duplicate schema_version rows"
    );
}

#[test]
fn deleting_a_node_cascades_edges_and_episode_nodes() {
    let (_dir, mut conn) = fresh_conn();
    SqliteSchemaMigrator
        .migrate_to_latest(&mut conn)
        .expect("migrate");

    conn.execute_batch(
        "INSERT INTO nodes (id, kind, name, source, created_at, updated_at, last_accessed_at)
             VALUES ('n1','Fact','a','test',0,0,0),
                    ('n2','Fact','b','test',0,0,0);
         INSERT INTO edges (id, src, dst, kind, created_at, provenance)
             VALUES ('e1','n1','n2','RELATED_TO',0,'test');
         INSERT INTO episodes (id, started_at, mode) VALUES ('ep1', 0, 'talk');
         INSERT INTO episode_nodes (episode_id, node_id) VALUES ('ep1','n1');",
    )
    .expect("seed data");

    conn.execute("DELETE FROM nodes WHERE id = 'n1'", [])
        .expect("delete node");

    let edges: i64 = conn
        .query_row("SELECT count(*) FROM edges", [], |r| r.get(0))
        .unwrap();
    let episode_nodes: i64 = conn
        .query_row("SELECT count(*) FROM episode_nodes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(edges, 0, "edge referencing deleted node must cascade");
    assert_eq!(episode_nodes, 0, "episode_nodes row must cascade");
}

#[test]
fn agent_ledger_stores_the_winning_rule_id() {
    let (_dir, mut conn) = fresh_conn();
    SqliteSchemaMigrator
        .migrate_to_latest(&mut conn)
        .expect("migrate");

    conn.execute(
        "INSERT INTO agent_ledger (run_id, seq, at, tool, args_json, decision, rule_id, prev_hash, hash)
         VALUES ('r', 0, 0, 'observe', '{}', 'auto', 'R-1', x'00', x'01')",
        [],
    )
    .expect("rule_id column must exist");
}

#[test]
fn a_database_written_under_a_lost_key_is_set_aside_and_a_fresh_one_opened() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("memory.db");
    {
        let mut conn = open_encrypted(&path, &"a".repeat(64)).expect("open old");
        SqliteSchemaMigrator
            .migrate_to_latest(&mut conn)
            .expect("migrate old");
    }

    let mut conn = hamnava_memory::db::open_encrypted_or_set_aside(&path, &"b".repeat(64))
        .expect("reopen under a new key");
    SqliteSchemaMigrator
        .migrate_to_latest(&mut conn)
        .expect("the fresh database migrates");

    let set_aside: Vec<String> = std::fs::read_dir(dir.path())
        .expect("read dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("memory.db.unreadable-"))
        .collect();
    assert_eq!(
        set_aside.len(),
        1,
        "old file kept, not deleted: {set_aside:?}"
    );
}

#[test]
fn migrating_creates_the_worker_tables_with_their_columns() {
    let (_dir, mut conn) = fresh_conn();
    SqliteSchemaMigrator
        .migrate_to_latest(&mut conn)
        .expect("migrate");

    for (table, columns) in [
        (
            "agent_workers",
            vec![
                "run_id",
                "parent_run_id",
                "name",
                "brief",
                "status",
                "report_json",
                "created_at",
                "ended_at",
            ],
        ),
        ("agent_worker_messages", vec!["run_id", "seq", "text", "at"]),
    ] {
        let mut stmt = conn
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .expect("prepare");
        let mut found: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        found.sort();
        let mut want: Vec<String> = columns.iter().map(|c| (*c).to_string()).collect();
        want.sort();
        assert_eq!(found, want, "columns of `{table}`");
    }
}
