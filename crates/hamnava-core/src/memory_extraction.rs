//! Post-response fact extraction.
//!
//! A low-cost completion call parses candidate tuples out of the
//! just-completed exchange against a strict JSON schema, then hands
//! them to `hamnava-memory::MemoryWriter`. `hamnava-memory` never
//! calls an LLM itself (§4.1's dependency direction) — this
//! orchestration lives here instead.
//!
//! Note on model selection: the plan's own brief suggested a
//! `ChatRequest::extraction_call` builder that would request
//! `claude-haiku-4-5`/`effort: low` specifically for this call. As of M3,
//! `Provider`/`ChatRequest` have no per-call model or effort override —
//! a `Provider` is constructed once with a fixed model from
//! `AnthropicConfig`/`OllamaConfig`, and `ChatRequest` carries no field
//! to change it per request. A builder that claimed to select a
//! different, cheaper model would not actually do so, so this module
//! reuses whichever `Provider` the caller passes (the same one driving
//! the main chat) rather than adding a constructor that can't deliver
//! what its name promises. Per-call model selection for extraction is a
//! reasonable follow-up for a later milestone once `hamnava-llm`
//! supports it.
use std::sync::Arc;

use futures_util::StreamExt;
use hamnava_llm::{ChatEvent, ChatRequest, Provider};
use hamnava_memory::{CandidateTuple, EdgeKind, MemoryWriter, WriteOutcome};
use hamnava_secrets::SecretStore;

/// Instructs the extractor to emit exactly one JSON array of candidate
/// tuples, or an empty array, and nothing else.
pub const EXTRACTION_SYSTEM_PROMPT: &str = r#"Extract factual tuples about the user or their environment from the exchange below. Output ONLY a JSON array, no prose, matching exactly:
[{"subject": string, "predicate": "USES"|"WORKS_ON"|"PREFERS"|"KNOWS"|"RELATED_TO"|"PART_OF"|"MENTIONED_IN"|"DEPENDS_ON"|"LEARNED_FROM", "object": string, "confidence": number between 0 and 1, "evidence_span": string}]
If there is nothing worth remembering, output []."#;

/// Maximum tokens allowed for the extractor's response — a JSON array of
/// a handful of short tuples never needs much room.
const EXTRACTION_MAX_TOKENS: u32 = 512;

/// Errors from the extraction pass. A local type, not `MemoryError`,
/// since this pass spans both `hamnava-llm` and `hamnava-memory`.
#[derive(Debug, thiserror::Error)]
pub enum ExtractionError {
    /// The completion call itself failed (network, auth, timeout, or a
    /// mid-stream provider error).
    #[error("provider error during extraction: {0}")]
    Provider(String),
    /// The extractor's output didn't parse as the strict JSON schema.
    #[error("extractor returned invalid JSON: {0}")]
    InvalidJson(String),
    /// Opening/migrating the database, loading the encryption key, or
    /// writing candidates failed.
    #[error("memory write failed: {0}")]
    Memory(#[from] hamnava_memory::MemoryError),
}

#[derive(serde::Deserialize)]
struct RawTuple {
    subject: String,
    predicate: String,
    object: String,
    confidence: f64,
    evidence_span: String,
}

/// Parses the extractor's strict JSON array into `CandidateTuple`s,
/// silently dropping (not erroring on) any tuple whose `predicate` isn't
/// one of the nine known `EdgeKind` values — a model hallucinating a
/// tenth predicate is a data-quality problem, not a hard failure.
fn parse_candidates(json_text: &str) -> Result<Vec<CandidateTuple>, ExtractionError> {
    let raw: Vec<RawTuple> =
        serde_json::from_str(json_text).map_err(|e| ExtractionError::InvalidJson(e.to_string()))?;
    Ok(raw
        .into_iter()
        .filter_map(|r| {
            EdgeKind::from_sql(&r.predicate).map(|predicate| CandidateTuple {
                subject: r.subject,
                predicate,
                object: r.object,
                confidence: r.confidence,
                evidence_span: r.evidence_span,
            })
        })
        .collect())
}

/// Runs one extraction pass over `transcript_text` and writes any
/// resulting candidates through `writer`.
///
/// # Errors
/// `ExtractionError::Provider` if the completion call fails,
/// `ExtractionError::InvalidJson` if the model's output cannot be parsed
/// as the strict schema, `ExtractionError::Memory` if the write fails.
pub async fn run_extraction_pass(
    provider: &dyn Provider,
    writer: &dyn MemoryWriter,
    transcript_text: &str,
) -> Result<WriteOutcome, ExtractionError> {
    let req = ChatRequest {
        system_prompt: EXTRACTION_SYSTEM_PROMPT.to_string(),
        memory_context: None,
        user_turn: transcript_text.to_string(),
        image: None,
        tool_schema: None,
        max_tokens: EXTRACTION_MAX_TOKENS,
    };
    let mut stream = provider
        .complete(req)
        .await
        .map_err(|e| ExtractionError::Provider(e.to_string()))?;

    let mut buf = String::new();
    while let Some(ev) = stream.next().await {
        match ev.map_err(|e| ExtractionError::Provider(e.to_string()))? {
            ChatEvent::TextDelta { text } => buf.push_str(&text),
            ChatEvent::Done { .. } => break,
            ChatEvent::Started { .. } | ChatEvent::ToolCall { .. } | ChatEvent::Usage(_) => {}
        }
    }

    let candidates = parse_candidates(buf.trim())?;
    let outcome = writer.write_candidates(candidates).await?;
    Ok(outcome)
}

/// Resolves the on-disk path to the memory database.
///
/// `$XDG_DATA_HOME/hamnava/memory.db`, falling back to
/// `$HOME/.local/share/hamnava/memory.db` per the XDG base directory
/// spec when `XDG_DATA_HOME` is unset — the data-directory analogue of
/// `crate::config::config_path()`, which resolves the *config* file
/// instead. `pub` (not module-private) so the Inspector window's Tauri
/// commands (built in a later task, outside this crate) resolve the
/// exact same path this module's own extraction pass uses, rather than
/// duplicating XDG logic that could drift out of sync.
///
/// # Examples
/// ```
/// use hamnava_core::memory_extraction::memory_db_path;
///
/// let path = memory_db_path();
/// assert!(path.ends_with("hamnava/memory.db"));
/// ```
#[must_use]
pub fn memory_db_path() -> std::path::PathBuf {
    let path = crate::paths::data_dir().join("memory.db");
    crate::paths::migrate_legacy(
        &path,
        std::path::Path::new(".local/share/hamnava/memory.db"),
    );
    path
}

/// Loads (or creates) the memory DB key on the blocking pool. Keychain
/// access is synchronous and, on Linux, drives zbus's own blocking layer,
/// which panics if called from a Tokio worker thread.
pub(crate) async fn load_db_key(secrets: &Arc<dyn SecretStore>) -> Result<String, ExtractionError> {
    let secrets = Arc::clone(secrets);
    tokio::task::spawn_blocking(move || hamnava_memory::secrets::load_or_create_db_key(&*secrets))
        .await
        .map_err(|_| hamnava_memory::MemoryError::KeyError)?
        .map_err(ExtractionError::from)
}

/// Runs `open` (a memory writer or retriever constructor) on the blocking
/// pool. Constructing either loads the embedding model, which on a cold
/// cache first downloads ~130 MB — far too long to hold a Tokio worker.
async fn open_on_blocking_pool<T: Send + 'static>(
    open: impl FnOnce() -> Result<T, hamnava_memory::MemoryError> + Send + 'static,
) -> Result<T, ExtractionError> {
    tokio::task::spawn_blocking(open)
        .await
        .map_err(|err| hamnava_memory::MemoryError::Sqlite(format!("embedder load task: {err}")))?
        .map_err(ExtractionError::from)
}

/// Opens the encrypted memory database, migrated to the latest schema, for
/// the agent ledger (`agent_ledger` lives in the same file as memory).
///
/// # Errors
/// `ExtractionError::Memory` if the key can't be loaded or the database
/// can't be opened or migrated.
pub(crate) async fn open_ledger_connection(
    secrets: &Arc<dyn SecretStore>,
) -> Result<rusqlite::Connection, ExtractionError> {
    let key = load_db_key(secrets).await?;
    let mut conn = hamnava_memory::db::open_encrypted_or_set_aside(&memory_db_path(), &key)?;
    hamnava_memory::migrations::SqliteSchemaMigrator.migrate_to_latest(&mut conn)?;
    Ok(conn)
}

/// Runs one full memory-extraction pass for the actor.
///
/// Resolves the on-disk memory database, materializes/loads its
/// encryption key, runs migrations if needed, and runs one extraction
/// pass — the full setup `hamnava-core`'s actor needs beyond what
/// [`run_extraction_pass`] itself does (which takes an already-open
/// `MemoryWriter`).
///
/// # Errors
/// `ExtractionError::Memory` if the database can't be opened/migrated or
/// the key can't be loaded/generated; otherwise as [`run_extraction_pass`].
pub async fn run_memory_extraction(
    provider: &dyn Provider,
    secrets: &Arc<dyn SecretStore>,
    transcript_text: &str,
) -> Result<WriteOutcome, ExtractionError> {
    let path = memory_db_path();
    let key = load_db_key(secrets).await?;

    {
        let mut conn = hamnava_memory::db::open_encrypted_or_set_aside(&path, &key)?;
        hamnava_memory::migrations::SqliteSchemaMigrator.migrate_to_latest(&mut conn)?;
    }

    let writer = open_on_blocking_pool(move || {
        hamnava_memory::writer::SqliteMemoryWriter::open(&path, &key)
    })
    .await?;
    run_extraction_pass(provider, &writer, transcript_text).await
}

/// Runs one retrieval pass for `query`, returning the rendered
/// `<memory_context trust="data">` block, or `None` if nothing scored
/// high enough.
///
/// Splices into the next `ChatRequest`. Mirrors
/// [`run_memory_extraction`]'s DB-open shape but for the read
/// side of M5's exit criterion (`DESIGN_Core.md` §12: "a fact stated in
/// one session is recalled in the next after a restart") — without this,
/// `MemoryRetriever` runs in tests but never reaches a live conversation.
///
/// # Errors
/// `ExtractionError::Memory` if the database can't be opened/migrated or
/// the key can't be loaded/generated.
pub async fn retrieve_memory_context(
    secrets: &Arc<dyn SecretStore>,
    query: &str,
    top_k: u32,
    token_budget: u32,
) -> Result<Option<String>, ExtractionError> {
    let path = memory_db_path();
    let key = load_db_key(secrets).await?;

    {
        let mut conn = hamnava_memory::db::open_encrypted_or_set_aside(&path, &key)?;
        hamnava_memory::migrations::SqliteSchemaMigrator.migrate_to_latest(&mut conn)?;
    }

    let retriever = open_on_blocking_pool(move || {
        hamnava_memory::retrieval::SqliteMemoryRetriever::open(
            &path,
            &key,
            top_k as usize,
            token_budget as usize,
        )
    })
    .await?;
    let result = hamnava_memory::MemoryRetriever::retrieve(&retriever, query).await?;
    Ok(if result.nodes.is_empty() {
        None
    } else {
        Some(result.rendered_block)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_well_formed_candidate_array() {
        let json = r#"[{"subject":"user","predicate":"PREFERS","object":"dark mode","confidence":0.9,"evidence_span":"I like dark mode"}]"#;
        let out = parse_candidates(json).expect("parse");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].object, "dark mode");
    }

    #[test]
    fn drops_tuples_with_unknown_predicate_without_erroring() {
        let json = r#"[{"subject":"user","predicate":"TELEPORTS_TO","object":"mars","confidence":0.9,"evidence_span":"x"}]"#;
        let out = parse_candidates(json).expect("parse");
        assert!(out.is_empty());
    }

    #[test]
    fn empty_array_parses_to_no_candidates() {
        let out = parse_candidates("[]").expect("parse");
        assert!(out.is_empty());
    }

    #[test]
    fn malformed_json_is_an_error_not_a_panic() {
        assert!(parse_candidates("not json").is_err());
    }
}
