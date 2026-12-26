//! Append-only, hash-chained ledger (SEC-33). Writes to the `agent_ledger`
//! table `hamnava-memory` (M5) already created — this module does not
//! define or migrate that schema.
use serde::Serialize;

use crate::error::AgentError;
use crate::policy::{LedgerEntry, PolicyClass};
use crate::tool::ToolCall;

/// Storage backend for ledger rows. `hamnava-core`'s wiring (outside this
/// crate) implements this over the real `SQLCipher` `agent_ledger` table;
/// tests use an in-memory implementation.
pub trait LedgerStore: Send + Sync {
    /// Inserts a new row with `outcome = None` (SQL `NULL`, rendered as
    /// `Pending` at the UI boundary).
    ///
    /// # Errors
    /// Returns [`AgentError::Storage`] on any backing-store failure.
    fn insert_pending(&self, run_id: &str, entry: &LedgerEntry) -> Result<(), AgentError>;

    /// Stores the final outcome of the row at `seq` together with its new
    /// `hash`: the outcome is part of what the hash covers, so completing
    /// a row re-seals it.
    ///
    /// # Errors
    /// Returns [`AgentError::Storage`] if the row does not exist or the
    /// update fails.
    fn complete(
        &self,
        run_id: &str,
        seq: u32,
        outcome: &str,
        hash: &[u8; 32],
    ) -> Result<(), AgentError>;

    /// Returns every row for `run_id`, ordered by `seq` ascending.
    ///
    /// # Errors
    /// Returns [`AgentError::Storage`] on a backing-store failure.
    fn rows(&self, run_id: &str) -> Result<Vec<LedgerEntry>, AgentError>;
}

/// The bytes a row's hash covers: everything but the `hash` field itself,
/// so neither the outcome nor the winning rule id can be rewritten
/// without breaking the chain.
#[derive(Serialize)]
struct HashableEntry<'entry> {
    step: u32,
    tool_call: &'entry ToolCall,
    class: PolicyClass,
    rule_id: &'entry Option<String>,
    outcome: &'entry Option<String>,
    prev_hash: [u8; 32],
    timestamp_ms: u64,
}

/// Canonical JSON for hashing: sorted keys so the digest is independent of
/// struct field declaration order or serializer whims.
fn hashable_json(entry: &LedgerEntry) -> Result<String, AgentError> {
    let view = HashableEntry {
        step: entry.step,
        tool_call: &entry.tool_call,
        class: entry.class,
        rule_id: &entry.rule_id,
        outcome: &entry.outcome,
        prev_hash: entry.prev_hash,
        timestamp_ms: entry.timestamp_ms,
    };
    let value = serde_json::to_value(&view).map_err(|e| AgentError::Storage(e.to_string()))?;
    canonicalize(&value)
}

fn canonicalize(value: &serde_json::Value) -> Result<String, AgentError> {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(&String, &serde_json::Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            let mut parts = Vec::with_capacity(entries.len());
            for (key, val) in entries {
                parts.push(format!("{key:?}:{}", canonicalize(val)?));
            }
            Ok(format!("{{{}}}", parts.join(",")))
        }
        serde_json::Value::Array(items) => {
            let parts: Result<Vec<String>, AgentError> = items.iter().map(canonicalize).collect();
            Ok(format!("[{}]", parts?.join(",")))
        }
        other => serde_json::to_string(other).map_err(|e| AgentError::Storage(e.to_string())),
    }
}

fn chain_hash(entry: &LedgerEntry) -> Result<[u8; 32], AgentError> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&entry.prev_hash);
    hasher.update(hashable_json(entry)?.as_bytes());
    Ok(*hasher.finalize().as_bytes())
}

/// Recomputes the hash chain over `rows`, assumed sorted by `step`.
///
/// Returns `Ok(())` iff every
/// `hash_n = blake3(prev_hash_n || canonical_json(entry_n))` holds and each
/// row's `prev_hash` is the previous row's `hash` (all zeros for the
/// first). This catches edits, reordering and deleted *interior* rows; it
/// cannot see missing trailing rows — use [`verify_chain_to`] with the
/// head recorded outside the table for that.
///
/// # Errors
/// Returns [`AgentError::LedgerBroken`] naming the first `seq` at which
/// the recomputed hash does not match the stored hash.
pub fn verify_chain(rows: &[LedgerEntry]) -> Result<(), AgentError> {
    let mut prev = [0u8; 32];
    for row in rows {
        if row.prev_hash != prev || chain_hash(row)? != row.hash {
            return Err(AgentError::LedgerBroken { seq: row.step });
        }
        prev = row.hash;
    }
    Ok(())
}

/// The chain's current end: how many rows it has and the last row's hash.
/// Persisting it outside the `agent_ledger` table is what makes
/// truncation detectable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedgerHead {
    /// Number of rows appended so far.
    pub len: u32,
    /// Hash of the most recent row (all zeros for an empty chain).
    pub hash: [u8; 32],
}

/// Verifies `rows` as [`verify_chain`] does and additionally that they end
/// exactly at `head`.
///
/// # Errors
/// Returns [`AgentError::LedgerBroken`] if the chain is internally broken
/// or if rows are missing from the end (including an emptied table).
pub fn verify_chain_to(rows: &[LedgerEntry], head: &LedgerHead) -> Result<(), AgentError> {
    verify_chain(rows)?;
    let len = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    let last = rows.last().map_or([0u8; 32], |r| r.hash);
    if len != head.len || last != head.hash {
        return Err(AgentError::LedgerBroken {
            seq: rows.last().map_or(0, |r| r.step.saturating_add(1)),
        });
    }
    Ok(())
}

/// In-process hash-chain state plus the pluggable store. One `Ledger` per
/// agent run.
#[derive(Debug)]
pub struct Ledger<S: LedgerStore> {
    store: S,
    head: LedgerHead,
    pending: Option<LedgerEntry>,
}

impl<S: LedgerStore> Ledger<S> {
    /// Starts a fresh chain (all-zero genesis hash) over `store`.
    #[must_use]
    pub const fn new(store: S) -> Self {
        Self {
            store,
            head: LedgerHead {
                len: 0,
                hash: [0u8; 32],
            },
            pending: None,
        }
    }

    /// Exposes the underlying store — used by tests and by `verify_chain`
    /// callers that re-read a run's rows.
    #[must_use]
    pub const fn store(&self) -> &S {
        &self.store
    }

    /// The chain's current end. The caller persists it after every write
    /// and passes it to [`verify_chain_to`] when auditing.
    #[must_use]
    pub const fn head(&self) -> LedgerHead {
        self.head
    }

    /// Writes a new row with `outcome = None` (SEC-33: recorded *before*
    /// execution) and advances the chain head. At most one row is pending
    /// at a time: the previous one must be completed first, because
    /// completing re-seals its hash and the next row chains off the result.
    ///
    /// # Errors
    /// Returns [`AgentError::Storage`] on a backing-store failure, a JSON
    /// serialization failure while computing the hash, or if the previous
    /// row is still pending.
    pub fn append_pending(
        &mut self,
        run_id: &str,
        step: u32,
        call: ToolCall,
        class: PolicyClass,
        rule_id: Option<String>,
    ) -> Result<(), AgentError> {
        if self.pending.is_some() {
            return Err(AgentError::Storage(
                "previous ledger row is still pending".into(),
            ));
        }
        let timestamp_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let mut entry = LedgerEntry {
            step,
            tool_call: call,
            class,
            rule_id,
            outcome: None,
            prev_hash: self.head.hash,
            hash: [0u8; 32],
            timestamp_ms,
        };
        entry.hash = chain_hash(&entry)?;
        self.store.insert_pending(run_id, &entry)?;
        self.head = LedgerHead {
            len: self.head.len.saturating_add(1),
            hash: entry.hash,
        };
        self.pending = Some(entry);
        Ok(())
    }

    /// Records the final outcome for `step` after execution completes and
    /// re-seals the row so its hash covers the outcome.
    ///
    /// # Errors
    /// Returns [`AgentError::Storage`] if `step` is not the pending row or
    /// the store update fails.
    pub fn complete(&mut self, run_id: &str, step: u32, outcome: &str) -> Result<(), AgentError> {
        let mut entry = match self.pending.take() {
            Some(entry) if entry.step == step => entry,
            other => {
                self.pending = other;
                return Err(AgentError::Storage(format!(
                    "ledger step {step} is not pending"
                )));
            }
        };
        entry.outcome = Some(outcome.to_string());
        let hash = chain_hash(&entry)?;
        if let Err(e) = self.store.complete(run_id, step, outcome, &hash) {
            entry.outcome = None;
            self.pending = Some(entry);
            return Err(e);
        }
        self.head.hash = hash;
        Ok(())
    }
}
