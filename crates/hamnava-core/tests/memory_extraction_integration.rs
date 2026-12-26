//! Exercises `run_extraction_pass` end-to-end against a real (tempdir,
//! SQLCipher) database and a scripted `MockProvider`, verifying the
//! extraction call's output actually reaches `hamnava-memory` and the
//! reported counts match.
//!
//! Uses `SqliteMemoryWriter::open_with_embed_fn` with a deterministic
//! fake embedder rather than `open()`: the real `Embedder` needs a live
//! model download that this sandbox's network/hf-hub version
//! combination cannot complete (root-caused in hamnava-memory's
//! writer.rs doc comment, Task 11). This doesn't weaken what the test
//! verifies — confidence-threshold gating and the extraction-to-write
//! pipeline don't depend on real embedding values.
use hamnava_core::memory_extraction::run_extraction_pass;
use hamnava_llm::testing::{MockProvider, MockResponse};
use hamnava_llm::{ChatEvent, ProviderId, StopReason};
use hamnava_memory::db::open_encrypted;
use hamnava_memory::embeddings::EMBEDDING_DIM;
use hamnava_memory::migrations::SqliteSchemaMigrator;
use hamnava_memory::writer::SqliteMemoryWriter;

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
async fn extraction_pass_writes_candidates_and_reports_counts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory.db");
    let key = "d".repeat(64);
    {
        let mut conn = open_encrypted(&path, &key).unwrap();
        SqliteSchemaMigrator.migrate_to_latest(&mut conn).unwrap();
    }
    let writer = SqliteMemoryWriter::open_with_embed_fn(&path, &key, fake_embed);

    let provider = MockProvider::new(ProviderId::Ollama);
    provider.push(MockResponse::Events(vec![
        ChatEvent::TextDelta {
            text: r#"[{"subject":"user","predicate":"PREFERS","object":"tabs over spaces","confidence":0.85,"evidence_span":"I prefer tabs"}]"#.to_string(),
        },
        ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        },
    ]));

    let outcome = run_extraction_pass(&provider, &writer, "user said they prefer tabs over spaces")
        .await
        .expect("extraction pass");
    assert_eq!(outcome.nodes_written, 1);
    assert_eq!(outcome.tentative, 0);
}

#[tokio::test]
async fn extraction_pass_writes_nothing_for_an_empty_candidate_array() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory.db");
    let key = "e".repeat(64);
    {
        let mut conn = open_encrypted(&path, &key).unwrap();
        SqliteSchemaMigrator.migrate_to_latest(&mut conn).unwrap();
    }
    let writer = SqliteMemoryWriter::open_with_embed_fn(&path, &key, fake_embed);

    let provider = MockProvider::new(ProviderId::Ollama);
    provider.push(MockResponse::Events(vec![
        ChatEvent::TextDelta {
            text: "[]".to_string(),
        },
        ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        },
    ]));

    let outcome = run_extraction_pass(&provider, &writer, "nothing memorable was said")
        .await
        .expect("extraction pass");
    assert_eq!(outcome.nodes_written, 0);
    assert_eq!(outcome.tentative, 0);
}

#[tokio::test]
async fn extraction_pass_surfaces_a_provider_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("memory.db");
    let key = "f".repeat(64);
    {
        let mut conn = open_encrypted(&path, &key).unwrap();
        SqliteSchemaMigrator.migrate_to_latest(&mut conn).unwrap();
    }
    let writer = SqliteMemoryWriter::open_with_embed_fn(&path, &key, fake_embed);

    let provider = MockProvider::new(ProviderId::Ollama);
    provider.push(MockResponse::Error(hamnava_llm::ProviderError::Timeout));

    let result = run_extraction_pass(&provider, &writer, "irrelevant").await;
    assert!(result.is_err());
}
