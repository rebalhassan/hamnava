use hamnava_memory::db::open_encrypted;
use hamnava_memory::inspector::{delete_node, list_nodes, search_nodes};
use hamnava_memory::migrations::SqliteSchemaMigrator;

fn seeded() -> (tempfile::TempDir, rusqlite::Connection) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory.db");
    let mut conn = open_encrypted(&path, &"e".repeat(64)).unwrap();
    SqliteSchemaMigrator.migrate_to_latest(&mut conn).unwrap();
    conn.execute_batch(
        "INSERT INTO nodes (id, kind, name, source, created_at, updated_at, last_accessed_at)
         VALUES ('n1','Fact','prefers dark mode','test',1,1,1),
                ('n2','Fact','works on hamnava project','test',2,2,2),
                ('n3','Fact','uses neovim','test',3,3,3);
         INSERT INTO edges (id, src, dst, kind, created_at, provenance)
             VALUES ('e1','n1','n2','RELATED_TO',1,'test');",
    )
    .unwrap();
    (dir, conn)
}

#[test]
fn list_nodes_returns_rows_newest_first_and_respects_limit() {
    let (_dir, conn) = seeded();
    let nodes = list_nodes(&conn, 2, 0).expect("list");
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].id, "n3"); // most recently created first
}

#[test]
fn search_nodes_matches_substring_case_insensitively() {
    let (_dir, conn) = seeded();
    let hits = search_nodes(&conn, "NEOVIM", 10).expect("search");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "n3");
}

#[test]
fn delete_node_cascades_related_edges() {
    let (_dir, conn) = seeded();
    delete_node(&conn, "n1").expect("delete");

    let remaining: i64 = conn
        .query_row("SELECT count(*) FROM nodes WHERE id='n1'", [], |r| r.get(0))
        .unwrap();
    let edges: i64 = conn
        .query_row("SELECT count(*) FROM edges", [], |r| r.get(0))
        .unwrap();
    assert_eq!(remaining, 0);
    assert_eq!(edges, 0, "edge referencing the deleted node must be gone");
}
