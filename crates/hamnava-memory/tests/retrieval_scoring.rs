use hamnava_memory::db::open_encrypted;
use hamnava_memory::embeddings::{embedding_to_blob, EMBEDDING_DIM};
use hamnava_memory::migrations::SqliteSchemaMigrator;
use hamnava_memory::retrieval::{MemoryRetriever, SqliteMemoryRetriever};

// Deterministic, content-derived fake embedding: the real Embedder needs a
// live model download that this sandbox cannot complete (see writer.rs's
// open_with_embed_fn doc comment for the root cause). Retrieval scoring
// doesn't depend on real embedding values here — n1 vs n2 are separated by
// salience/recency alone (see the comment in the first test below), and
// the truncation test only needs a valid, non-panicking embedding.
fn fake_embed(text: &str) -> Result<[f32; EMBEDDING_DIM], hamnava_memory::MemoryError> {
    let mut v = [0f32; EMBEDDING_DIM];
    for (i, b) in text.bytes().enumerate() {
        if let Some(slot) = v.get_mut(i % EMBEDDING_DIM) {
            *slot += f32::from(b) / 255.0;
        }
    }
    Ok(v)
}

fn seed_node(
    conn: &rusqlite::Connection,
    id: &str,
    name: &str,
    salience: f64,
    age_days: f64,
    vec_seed: f32,
) {
    let mut v = [0f32; EMBEDDING_DIM];
    v[0] = vec_seed;
    let blob = embedding_to_blob(&v);
    let now = 1_700_000_000_000i64;
    let created = now - (age_days * 86_400_000.0) as i64;
    conn.execute(
        "INSERT INTO nodes (id, kind, name, salience, embedding, source, created_at, updated_at, last_accessed_at)
         VALUES (?1, 'Fact', ?2, ?3, ?4, 'test', ?5, ?5, ?5)",
        rusqlite::params![id, name, salience, blob, created],
    ).unwrap();
}

#[tokio::test]
async fn retrieve_ranks_by_the_weighted_score_and_wraps_in_trust_data_block() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory.db");
    let mut conn = open_encrypted(&path, &"a".repeat(64)).unwrap();
    SqliteSchemaMigrator.migrate_to_latest(&mut conn).unwrap();

    // High salience, recent -> score >= 0.3*0.9 + 0.2*1.0 = 0.47 regardless
    // of similarity. Low salience, 60 days old, all-zero embedding (so
    // cosine_similarity is defined as 0.0 by convention) -> score is at
    // most 0.3*0.1 + 0.2*recency(60) ~= 0.068. n1 ranks first either way.
    seed_node(&conn, "n1", "prefers dark mode", 0.9, 0.0, 1.0);
    seed_node(&conn, "n2", "unrelated old fact", 0.1, 60.0, 0.0);
    drop(conn);

    let retriever =
        SqliteMemoryRetriever::open_with_embed_fn(&path, &"a".repeat(64), 8, 1500, fake_embed);
    let result = retriever
        .retrieve("dark mode preference")
        .await
        .expect("retrieve");

    assert!(!result.nodes.is_empty());
    assert_eq!(result.nodes[0].id, "n1");
    assert!(result.rendered_block.contains("trust=\"data\""));
    assert!(result.rendered_block.contains("prefers dark mode"));
}

#[tokio::test]
async fn retrieve_truncates_to_the_token_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory.db");
    let mut conn = open_encrypted(&path, &"a".repeat(64)).unwrap();
    SqliteSchemaMigrator.migrate_to_latest(&mut conn).unwrap();

    for i in 0..50 {
        let long_name = format!("fact number {i} ").repeat(20);
        seed_node(&conn, &format!("n{i}"), &long_name, 0.5, 1.0, 1.0);
    }
    drop(conn);

    // A tiny 20-token budget forces truncation well before all 50 nodes'
    // text would fit.
    let retriever =
        SqliteMemoryRetriever::open_with_embed_fn(&path, &"a".repeat(64), 8, 20, fake_embed);
    let result = retriever.retrieve("fact").await.expect("retrieve");

    // truncate_to_budget always force-includes at least one candidate even
    // if it alone exceeds the budget (never returns an empty block just
    // because the first item is large) — each seeded node's name alone is
    // ~60 words, so the correctly-truncated output here is close to one
    // node's worth (~85 words with header/tags), not the literal 20-token
    // budget. The invariant this test actually checks: truncation bounds
    // the block to roughly one node, not all 50 nodes' text (~3000+ words
    // untruncated).
    let approx_tokens = result.rendered_block.split_whitespace().count();
    assert!(
        approx_tokens <= 120,
        "expected truncation to bound the block to ~1 node's worth, got ~{approx_tokens} words"
    );
}
