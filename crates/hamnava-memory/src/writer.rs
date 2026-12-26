//! `MemoryWriter`: the single place model-derived candidate facts become
//! durable state, gated by redaction (FR-49), imperative rejection
//! (SEC-44), and confidence thresholds.
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;

use crate::db::open_encrypted;
use crate::embeddings::{embedding_to_blob, model_dir_for, Embedder, EMBEDDING_DIM};
use crate::error::MemoryError;
use crate::imperative::is_imperative;
use crate::redaction::redact;
use crate::types::CandidateTuple;

const CONFIDENCE_WRITE: f64 = 0.75;
const CONFIDENCE_TENTATIVE: f64 = 0.50;

/// Writes extraction candidates to the memory graph, subject to
/// redaction, imperative rejection, and confidence-threshold gating.
#[async_trait]
pub trait MemoryWriter: Send + Sync {
    /// Gates and writes each candidate. Never returns `Err` for a
    /// single rejected/dropped candidate — those are recorded to
    /// `audit` and skipped; `Err` is reserved for storage-layer failure.
    ///
    /// # Errors
    /// `MemoryError::Sqlite` if the database cannot be opened or a
    /// statement fails.
    async fn write_candidates(
        &self,
        tuples: Vec<CandidateTuple>,
    ) -> Result<WriteOutcome, MemoryError>;
}

/// Counts fed into `CoreEvent::MemoryWritten { nodes, tentative }`.
///
/// Read by the caller in `hamnava-core` (Task 14) — a deliberate
/// widening of the interface stub's `Result<(), MemoryError>`, since
/// §5.2 requires per-write node/tentative counts for that event, which
/// predates the interface stub. Callers that only care about success can
/// `let _ = outcome;`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WriteOutcome {
    /// Number of nodes written (normal + tentative).
    pub nodes_written: usize,
    /// Of `nodes_written`, how many were written tentative
    /// (`0.50..0.75` confidence).
    pub tentative: usize,
}

/// A boxed embedding function, so `SqliteMemoryWriter` can run against
/// either the real `Embedder` (production) or a fast, deterministic
/// stand-in (tests). See [`SqliteMemoryWriter::open_with_embed_fn`].
type EmbedFn = Box<dyn Fn(&str) -> Result<[f32; EMBEDDING_DIM], MemoryError> + Send + Sync>;

/// `SQLCipher`-backed `MemoryWriter`.
pub struct SqliteMemoryWriter {
    db_path: PathBuf,
    key_hex: String,
    embed: EmbedFn,
}

impl SqliteMemoryWriter {
    /// Opens a writer against the database at `db_path`, keyed with
    /// `key_hex`, and initializes the real embedding model.
    ///
    /// # Errors
    /// `MemoryError::Sqlite` if the DB cannot be opened, or embedder
    /// init fails.
    pub fn open(db_path: &Path, key_hex: &str) -> Result<Self, MemoryError> {
        let embedder = Embedder::shared(&model_dir_for(db_path))?;
        Ok(Self {
            db_path: db_path.to_path_buf(),
            key_hex: key_hex.to_string(),
            embed: Box::new(move |text| embedder.embed(text)),
        })
    }

    /// Opens a writer with a caller-supplied embedding function instead
    /// of loading the real ONNX model.
    ///
    /// The real `Embedder` loads a bundled model and, on a cold cache,
    /// fetches it from the network — slow, and unsuited to a fast unit
    /// test of confidence-threshold/redaction/imperative-rejection
    /// gating logic, which doesn't care what the embedding values are.
    /// Production code (`hamnava-core`, wired in a later task) always
    /// uses [`Self::open`]; this constructor exists for tests and other
    /// advanced callers that want to supply their own embedder.
    pub fn open_with_embed_fn(
        db_path: &Path,
        key_hex: &str,
        embed: impl Fn(&str) -> Result<[f32; EMBEDDING_DIM], MemoryError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            db_path: db_path.to_path_buf(),
            key_hex: key_hex.to_string(),
            embed: Box::new(embed),
        }
    }
}

#[async_trait]
impl MemoryWriter for SqliteMemoryWriter {
    async fn write_candidates(
        &self,
        tuples: Vec<CandidateTuple>,
    ) -> Result<WriteOutcome, MemoryError> {
        let conn = open_encrypted(&self.db_path, &self.key_hex)?;
        let now = now_unix_ms();
        let mut outcome = WriteOutcome::default();

        for tuple in tuples {
            let clean_object = redact(&tuple.object);
            let clean_evidence = redact(&tuple.evidence_span);

            if is_imperative(&clean_object) || is_imperative(&clean_evidence) {
                conn.execute(
                    "INSERT INTO audit (ts, action, target, details_redacted) VALUES (?1, 'candidate_rejected_imperative', NULL, ?2)",
                    rusqlite::params![now, clean_evidence],
                )?;
                continue;
            }

            if tuple.confidence < CONFIDENCE_TENTATIVE {
                conn.execute(
                    "INSERT INTO audit (ts, action, target, details_redacted) VALUES (?1, 'candidate_dropped_low_confidence', NULL, ?2)",
                    rusqlite::params![now, clean_evidence],
                )?;
                continue;
            }

            let tentative = tuple.confidence < CONFIDENCE_WRITE;
            let embedding = (self.embed)(&clean_object)?;
            let blob = embedding_to_blob(&embedding);
            let id = format!("n-{}", uuid_like(now, outcome.nodes_written));

            conn.execute(
                "INSERT INTO nodes (id, kind, name, body, salience, confidence, embedding,
                                     tentative, pinned, source, created_at, updated_at, last_accessed_at)
                 VALUES (?1, 'Fact', ?2, ?3, 0.5, ?4, ?5, ?6, 0, 'extractor:claude-haiku-4-5', ?7, ?7, ?7)",
                rusqlite::params![
                    id, clean_object, clean_evidence, tuple.confidence, blob,
                    i64::from(tentative), now
                ],
            )?;

            outcome.nodes_written += 1;
            if tentative {
                outcome.tentative += 1;
            }
        }

        Ok(outcome)
    }
}

#[allow(clippy::cast_possible_truncation)] // unix-ms timestamp, not security-relevant
fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Cheap, collision-resistant-enough id for MVP scale (not a UUID crate
/// dependency, since nothing here needs cross-machine uniqueness).
fn uuid_like(now_ms: i64, counter: usize) -> String {
    format!("{now_ms:x}-{counter:x}")
}
