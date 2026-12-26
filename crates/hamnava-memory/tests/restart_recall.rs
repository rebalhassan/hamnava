//! Exit criterion: "a fact stated in one session is recalled in the next
//! after a restart." Modeled here as two independent connections against
//! the same on-disk file/key — the writer's connection is fully dropped
//! before the retriever opens a fresh one, simulating a process restart.
//!
//! Uses SqliteMemoryWriter/SqliteMemoryRetriever's open_with_embed_fn
//! rather than open(): the real Embedder needs a live model download
//! that this sandbox cannot complete (see writer.rs's doc comment for
//! the root-caused hf-hub/ureq bug). This doesn't weaken what the test
//! actually verifies — with exactly one node ever written to the DB,
//! it is trivially the top-1 retrieval result regardless of what the
//! embedding vectors are; the behavior under test is restart-durability
//! and the write -> close -> reopen -> retrieve pipeline, not semantic
//! ranking.
use hamnava_memory::db::open_encrypted;
use hamnava_memory::embeddings::EMBEDDING_DIM;
use hamnava_memory::migrations::SqliteSchemaMigrator;
use hamnava_memory::retrieval::{MemoryRetriever, SqliteMemoryRetriever};
use hamnava_memory::types::{CandidateTuple, EdgeKind};
use hamnava_memory::writer::{MemoryWriter, SqliteMemoryWriter};

fn fake_embed(text: &str) -> Result<[f32; EMBEDDING_DIM], hamnava_memory::MemoryError> {
    let mut v = [0f32; EMBEDDING_DIM];
    for (i, b) in text.bytes().enumerate() {
        if let Some(slot) = v.get_mut(i % EMBEDDING_DIM) {
            *slot += f32::from(b) / 255.0;
        }
    }
    Ok(v)
}

#[tokio::test]
async fn fact_written_in_one_session_is_recalled_after_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("memory.db");
    let key = "c".repeat(64);

    {
        let mut conn = open_encrypted(&path, &key).expect("open");
        SqliteSchemaMigrator
            .migrate_to_latest(&mut conn)
            .expect("migrate");
    } // connection dropped — "session one" ends

    {
        let writer = SqliteMemoryWriter::open_with_embed_fn(&path, &key, fake_embed);
        let outcome = writer
            .write_candidates(vec![CandidateTuple {
                subject: "user".into(),
                predicate: EdgeKind::Prefers,
                object: "the neovim editor over vscode".into(),
                confidence: 0.9,
                evidence_span: "I always use neovim, never vscode".into(),
            }])
            .await
            .expect("write");
        assert_eq!(outcome.nodes_written, 1);
    } // writer dropped — connection fully closed, simulating app exit

    // "Restart": brand-new retriever, brand-new connection, same file + key.
    let retriever = SqliteMemoryRetriever::open_with_embed_fn(&path, &key, 8, 1500, fake_embed);
    let result = retriever
        .retrieve("what editor does the user prefer?")
        .await
        .expect("retrieve");

    assert!(
        result.nodes.iter().any(|n| n.name.contains("neovim")),
        "expected the neovim fact to be recalled after restart, got: {:?}",
        result.nodes.iter().map(|n| &n.name).collect::<Vec<_>>()
    );
}
