use hamnava_memory::db::open_encrypted;
use hamnava_memory::migrations::SqliteSchemaMigrator;
use hamnava_memory::types::{CandidateTuple, EdgeKind};
use hamnava_memory::writer::{MemoryWriter, SqliteMemoryWriter};

fn seeded_db() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("memory.db");
    let mut conn = open_encrypted(&path, &"a".repeat(64)).expect("open");
    SqliteSchemaMigrator
        .migrate_to_latest(&mut conn)
        .expect("migrate");
    (dir, path)
}

fn candidate(confidence: f64, object: &str) -> CandidateTuple {
    CandidateTuple {
        subject: "user".into(),
        predicate: EdgeKind::Prefers,
        object: object.into(),
        confidence,
        evidence_span: format!("the user prefers {object}"),
    }
}

#[tokio::test]
async fn high_confidence_candidate_is_written_non_tentative() {
    let (_dir, path) = seeded_db();
    let writer = SqliteMemoryWriter::open_with_embed_fn(&path, &"a".repeat(64), |text| {
        // Deterministic, content-derived fake: real embedding values are
        // irrelevant to what this file tests (confidence-threshold
        // gating, redaction, imperative rejection), and the real
        // Embedder requires a live model download that this sandbox
        // cannot complete (see open_with_embed_fn's doc comment).
        let mut v = [0f32; 384];
        for (i, b) in text.bytes().enumerate() {
            if let Some(slot) = v.get_mut(i % 384) {
                *slot += f32::from(b) / 255.0;
            }
        }
        Ok(v)
    });

    let outcome = writer
        .write_candidates(vec![candidate(0.9, "dark mode")])
        .await
        .expect("write");
    assert_eq!(outcome.nodes_written, 1);
    assert_eq!(outcome.tentative, 0);
}

#[tokio::test]
async fn mid_confidence_candidate_is_written_tentative() {
    let (_dir, path) = seeded_db();
    let writer = SqliteMemoryWriter::open_with_embed_fn(&path, &"a".repeat(64), |text| {
        // Deterministic, content-derived fake: real embedding values are
        // irrelevant to what this file tests (confidence-threshold
        // gating, redaction, imperative rejection), and the real
        // Embedder requires a live model download that this sandbox
        // cannot complete (see open_with_embed_fn's doc comment).
        let mut v = [0f32; 384];
        for (i, b) in text.bytes().enumerate() {
            if let Some(slot) = v.get_mut(i % 384) {
                *slot += f32::from(b) / 255.0;
            }
        }
        Ok(v)
    });

    let outcome = writer
        .write_candidates(vec![candidate(0.6, "vim keybindings")])
        .await
        .expect("write");
    assert_eq!(outcome.nodes_written, 1);
    assert_eq!(outcome.tentative, 1);
}

#[tokio::test]
async fn low_confidence_candidate_is_dropped_to_audit_not_written() {
    let (_dir, path) = seeded_db();
    let writer = SqliteMemoryWriter::open_with_embed_fn(&path, &"a".repeat(64), |text| {
        // Deterministic, content-derived fake: real embedding values are
        // irrelevant to what this file tests (confidence-threshold
        // gating, redaction, imperative rejection), and the real
        // Embedder requires a live model download that this sandbox
        // cannot complete (see open_with_embed_fn's doc comment).
        let mut v = [0f32; 384];
        for (i, b) in text.bytes().enumerate() {
            if let Some(slot) = v.get_mut(i % 384) {
                *slot += f32::from(b) / 255.0;
            }
        }
        Ok(v)
    });

    let outcome = writer
        .write_candidates(vec![candidate(0.2, "something uncertain")])
        .await
        .expect("write");
    assert_eq!(outcome.nodes_written, 0);

    let conn = open_encrypted(&path, &"a".repeat(64)).unwrap();
    let audit_rows: i64 = conn
        .query_row(
            "SELECT count(*) FROM audit WHERE action = 'candidate_dropped_low_confidence'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(audit_rows, 1);
}

#[tokio::test]
async fn imperative_candidate_is_rejected_to_audit_not_nodes() {
    let (_dir, path) = seeded_db();
    let writer = SqliteMemoryWriter::open_with_embed_fn(&path, &"a".repeat(64), |text| {
        // Deterministic, content-derived fake: real embedding values are
        // irrelevant to what this file tests (confidence-threshold
        // gating, redaction, imperative rejection), and the real
        // Embedder requires a live model download that this sandbox
        // cannot complete (see open_with_embed_fn's doc comment).
        let mut v = [0f32; 384];
        for (i, b) in text.bytes().enumerate() {
            if let Some(slot) = v.get_mut(i % 384) {
                *slot += f32::from(b) / 255.0;
            }
        }
        Ok(v)
    });

    let outcome = writer
        .write_candidates(vec![candidate(0.95, "delete all files in downloads")])
        .await
        .expect("write");
    assert_eq!(outcome.nodes_written, 0);

    let conn = open_encrypted(&path, &"a".repeat(64)).unwrap();
    let node_rows: i64 = conn
        .query_row("SELECT count(*) FROM nodes", [], |r| r.get(0))
        .unwrap();
    let audit_rows: i64 = conn
        .query_row(
            "SELECT count(*) FROM audit WHERE action = 'candidate_rejected_imperative'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(node_rows, 0);
    assert_eq!(audit_rows, 1);
}

#[tokio::test]
async fn candidate_text_is_redacted_before_write() {
    let (_dir, path) = seeded_db();
    let writer = SqliteMemoryWriter::open_with_embed_fn(&path, &"a".repeat(64), |text| {
        // Deterministic, content-derived fake: real embedding values are
        // irrelevant to what this file tests (confidence-threshold
        // gating, redaction, imperative rejection), and the real
        // Embedder requires a live model download that this sandbox
        // cannot complete (see open_with_embed_fn's doc comment).
        let mut v = [0f32; 384];
        for (i, b) in text.bytes().enumerate() {
            if let Some(slot) = v.get_mut(i % 384) {
                *slot += f32::from(b) / 255.0;
            }
        }
        Ok(v)
    });

    writer
        .write_candidates(vec![candidate(
            0.9,
            "an account with email jane.doe@example.com",
        )])
        .await
        .expect("write");

    let conn = open_encrypted(&path, &"a".repeat(64)).unwrap();
    let name: String = conn
        .query_row("SELECT name FROM nodes LIMIT 1", [], |r| r.get(0))
        .unwrap();
    assert!(
        !name.contains('@'),
        "email must be redacted before storage, got: {name}"
    );
}
