//! Hash-chain behaviour of the agent ledger.
use std::sync::Mutex;

use hamnava_agent::ledger::{verify_chain, verify_chain_to, Ledger, LedgerStore};
use hamnava_agent::tool::ToolCall;
use hamnava_agent::{AgentError, LedgerEntry, PolicyClass};

#[derive(Default)]
struct InMemoryStore {
    rows: Mutex<Vec<LedgerEntry>>,
}

impl LedgerStore for InMemoryStore {
    fn insert_pending(&self, _run_id: &str, entry: &LedgerEntry) -> Result<(), AgentError> {
        self.rows.lock().unwrap().push(entry.clone());
        Ok(())
    }

    fn complete(
        &self,
        _run_id: &str,
        seq: u32,
        outcome: &str,
        hash: &[u8; 32],
    ) -> Result<(), AgentError> {
        let mut rows = self.rows.lock().unwrap();
        let row = rows
            .iter_mut()
            .find(|r| r.step == seq)
            .ok_or(AgentError::Storage("missing row".into()))?;
        row.outcome = Some(outcome.to_string());
        row.hash = *hash;
        drop(rows);
        Ok(())
    }

    fn rows(&self, _run_id: &str) -> Result<Vec<LedgerEntry>, AgentError> {
        Ok(self.rows.lock().unwrap().clone())
    }
}

fn wait() -> ToolCall {
    ToolCall::Wait { ms: 100 }
}

fn ledger_with_steps(n: u32) -> Ledger<InMemoryStore> {
    let mut ledger = Ledger::new(InMemoryStore::default());
    for step in 0..n {
        ledger
            .append_pending("run-1", step, wait(), PolicyClass::Auto, None)
            .unwrap();
        ledger.complete("run-1", step, "ok").unwrap();
    }
    ledger
}

#[test]
fn chain_verifies_over_a_generated_sequence() {
    let ledger = ledger_with_steps(5);
    let rows = ledger.store().rows("run-1").unwrap();
    assert_eq!(rows.len(), 5);
    verify_chain(&rows).expect("chain should verify after outcomes are filled in");
}

#[test]
fn a_pending_last_row_still_verifies() {
    let mut ledger = ledger_with_steps(2);
    ledger
        .append_pending("run-1", 2, wait(), PolicyClass::Auto, None)
        .unwrap();
    let rows = ledger.store().rows("run-1").unwrap();
    assert_eq!(rows[2].outcome, None);
    verify_chain(&rows).unwrap();
}

#[test]
fn tampering_a_hash_byte_breaks_verification() {
    let mut rows = ledger_with_steps(3).store().rows("run-1").unwrap();
    rows[1].hash[0] ^= 0xFF;
    let err = verify_chain(&rows).unwrap_err();
    assert!(matches!(err, AgentError::LedgerBroken { seq: 1 }));
}

#[test]
fn tampering_a_recorded_tool_call_breaks_verification() {
    let mut rows = ledger_with_steps(3).store().rows("run-1").unwrap();
    rows[2].tool_call = ToolCall::Done {
        summary: "rewritten".into(),
    };
    let err = verify_chain(&rows).unwrap_err();
    assert!(matches!(err, AgentError::LedgerBroken { seq: 2 }));
}

#[test]
fn rewriting_an_outcome_breaks_verification() {
    // SEC-33: "blocked" must not be quietly turned into "executed".
    let mut ledger = Ledger::new(InMemoryStore::default());
    ledger
        .append_pending("run-1", 0, wait(), PolicyClass::Blocked, None)
        .unwrap();
    ledger.complete("run-1", 0, "blocked: nope").unwrap();
    let mut rows = ledger.store().rows("run-1").unwrap();
    verify_chain(&rows).unwrap();
    rows[0].outcome = Some("executed".into());
    let err = verify_chain(&rows).unwrap_err();
    assert!(matches!(err, AgentError::LedgerBroken { seq: 0 }));
}

#[test]
fn the_winning_rule_id_is_recorded_and_tamper_evident() {
    let mut ledger = Ledger::new(InMemoryStore::default());
    ledger
        .append_pending(
            "run-1",
            0,
            wait(),
            PolicyClass::Blocked,
            Some("block-chord-power".into()),
        )
        .unwrap();
    let mut rows = ledger.store().rows("run-1").unwrap();
    assert_eq!(rows[0].rule_id.as_deref(), Some("block-chord-power"));
    verify_chain(&rows).unwrap();
    rows[0].rule_id = Some("some-other-rule".into());
    assert!(verify_chain(&rows).is_err());
}

#[test]
fn dropping_a_middle_row_breaks_verification() {
    let mut rows = ledger_with_steps(3).store().rows("run-1").unwrap();
    rows.remove(1);
    let err = verify_chain(&rows).unwrap_err();
    assert!(matches!(err, AgentError::LedgerBroken { seq: 2 }));
}

#[test]
fn dropping_the_last_row_is_caught_against_the_recorded_head() {
    let ledger = ledger_with_steps(3);
    let head = ledger.head();
    let mut rows = ledger.store().rows("run-1").unwrap();
    verify_chain_to(&rows, &head).expect("intact ledger matches its head");

    rows.pop();
    // The truncated prefix is still a valid chain on its own...
    verify_chain(&rows).unwrap();
    // ...which is why the head recorded outside the table is needed.
    assert!(verify_chain_to(&rows, &head).is_err());
}

#[test]
fn an_emptied_table_is_caught_against_the_recorded_head() {
    let ledger = ledger_with_steps(2);
    let head = ledger.head();
    assert!(verify_chain_to(&[], &head).is_err());
}

#[test]
fn completing_a_step_that_is_not_pending_is_an_error() {
    let mut ledger = ledger_with_steps(1);
    assert!(ledger.complete("run-1", 0, "again").is_err());
    assert!(ledger.complete("run-1", 7, "never appended").is_err());
}

#[test]
fn pending_outcome_is_recorded_before_completion() {
    let mut ledger = Ledger::new(InMemoryStore::default());
    ledger
        .append_pending("run-1", 0, ToolCall::Observe, PolicyClass::Auto, None)
        .unwrap();
    let rows = ledger.store().rows("run-1").unwrap();
    assert_eq!(rows[0].outcome, None); // Pending == None until complete() runs
}
