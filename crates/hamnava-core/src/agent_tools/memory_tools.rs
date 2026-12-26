//! Agent memory writes and retrieval use the existing gated `SQLCipher` store.
use hamnava_memory::{CandidateTuple, EdgeKind, MemoryRetriever, MemoryWriter};
use std::path::Path;

async fn remember_with(writer: &dyn MemoryWriter, fact: &str) -> Result<String, String> {
    let outcome = writer
        .write_candidates(vec![CandidateTuple {
            subject: "user".into(),
            predicate: EdgeKind::RelatedTo,
            object: fact.into(),
            confidence: 0.9,
            evidence_span: fact.into(),
        }])
        .await
        .map_err(|e| e.to_string())?;
    if outcome.nodes_written == 0 {
        return Err("the fact was rejected by memory safety checks".into());
    }
    Ok("remembered".into())
}
async fn recall_with(retriever: &dyn MemoryRetriever, query: &str) -> Result<String, String> {
    let result = retriever.retrieve(query).await.map_err(|e| e.to_string())?;
    Ok(if result.nodes.is_empty() {
        "nothing relevant in memory".into()
    } else {
        result.rendered_block
    })
}
pub(crate) async fn remember(path: &Path, key: &str, fact: &str) -> Result<String, String> {
    let path = path.to_owned();
    let key = zeroize::Zeroizing::new(key.to_owned());
    let fact = fact.to_owned();
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let writer = hamnava_memory::writer::SqliteMemoryWriter::open(&path, &key)
            .map_err(|e| e.to_string())?;
        runtime.block_on(remember_with(&writer, &fact))
    })
    .await
    .map_err(|e| e.to_string())?
}
pub(crate) async fn recall(path: &Path, key: &str, query: &str) -> Result<String, String> {
    let path = path.to_owned();
    let key = zeroize::Zeroizing::new(key.to_owned());
    let query = query.to_owned();
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let retriever = hamnava_memory::retrieval::SqliteMemoryRetriever::open(&path, &key, 5, 400)
            .map_err(|e| e.to_string())?;
        runtime.block_on(recall_with(&retriever, &query))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_memory::{
        embeddings::EMBEDDING_DIM, retrieval::SqliteMemoryRetriever, writer::SqliteMemoryWriter,
    };
    #[tokio::test]
    async fn remembered_fact_is_recalled_from_a_real_encrypted_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.db");
        let key = "d".repeat(64);
        let mut conn = hamnava_memory::db::open_encrypted(&path, &key).unwrap();
        hamnava_memory::migrations::SqliteSchemaMigrator
            .migrate_to_latest(&mut conn)
            .unwrap();
        let embed = |_: &str| Ok([1.0; EMBEDDING_DIM]);
        let writer = SqliteMemoryWriter::open_with_embed_fn(&path, &key, embed);
        assert_eq!(
            remember_with(&writer, "I prefer dark mode").await.unwrap(),
            "remembered"
        );
        let retriever = SqliteMemoryRetriever::open_with_embed_fn(&path, &key, 5, 400, embed);
        assert!(recall_with(&retriever, "dark mode")
            .await
            .unwrap()
            .contains("dark mode"));
    }
}
