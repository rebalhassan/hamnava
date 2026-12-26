//! A scripted three-step run — observe, type text (confirmed by the
//! user), done — drives the real loop and leaves a verifiable ledger.
use std::collections::VecDeque;
use std::sync::Mutex;

use async_trait::async_trait;
use hamnava_agent::ledger::{verify_chain, verify_chain_to, Ledger, LedgerStore};
use hamnava_agent::policy::rules::PolicyFile;
use hamnava_agent::{
    AgentError, AgentLoop, AgentLoopLimits, AgentProvider, AgentState, LedgerEntry, PlannedCall,
    PolicyClass, PolicyContext, ToolCall, ToolSchema, TrustLevel,
};
use hamnava_platform::ForegroundWindowInfo;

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
            .ok_or_else(|| AgentError::Storage(format!("no row {seq}")))?;
        row.outcome = Some(outcome.to_string());
        row.hash = *hash;
        Ok(())
    }

    fn rows(&self, _run_id: &str) -> Result<Vec<LedgerEntry>, AgentError> {
        Ok(self.rows.lock().unwrap().clone())
    }
}

struct ScriptedProvider {
    script: Mutex<VecDeque<ToolCall>>,
}

#[async_trait]
impl AgentProvider for ScriptedProvider {
    async fn plan(&self, _prompt: &str, _schema: &[ToolSchema]) -> Result<PlannedCall, AgentError> {
        let next = self.script.lock().unwrap().pop_front();
        Ok(next.map_or_else(
            || PlannedCall::Text("script exhausted".into()),
            |call| PlannedCall::Tools(vec![call], String::new()),
        ))
    }
}

fn ctx() -> PolicyContext {
    PolicyContext {
        foreground: Some(ForegroundWindowInfo {
            title: Some("App".into()),
            app_id: Some("app".into()),
        }),
        last_observation_text: None,
        trust_level: TrustLevel::Supervised,
        session_clicks_last_second: 0,
        session_chars_typed_last_second: 0,
        pointer_tracking_available: false,
        mcp_auto_approved: false,
        builtin_auto_approved: false,
        builtin_ask_required: false,
        target_exists: false,
        created_by_this_run: false,
        url_known: false,
    }
}

#[tokio::test]
async fn a_scripted_three_step_task_completes_with_a_verifiable_ledger() {
    let provider = ScriptedProvider {
        script: Mutex::new(VecDeque::from([
            ToolCall::Observe,
            ToolCall::TypeText {
                text: "hello".into(),
            },
            ToolCall::Done {
                summary: "typed a greeting".into(),
            },
        ])),
    };
    let mut agent = AgentLoop::new(
        "run-e2e-1".into(),
        "type a greeting".into(),
        Ledger::new(InMemoryStore::default()),
        PolicyFile::load_bundled().unwrap(),
        provider,
        AgentLoopLimits {
            max_steps: 30,
            max_wall_seconds: 180,
            max_consecutive_failures: 5,
            max_ask_user_calls: 3,
        },
        ctx(),
    );

    let mut confirms = 0;
    for _ in 0..12 {
        let mut report = agent.run_step().await.unwrap();
        if report.state == AgentState::AwaitingConfirm {
            confirms += 1;
            report = agent.resolve_confirm(true).unwrap();
        }
        if let Some(call) = report.execute {
            agent
                .record_outcome(Ok(format!("ran {}", call.name())))
                .unwrap();
        }
        if agent.state() == AgentState::Done {
            break;
        }
    }

    assert_eq!(agent.state(), AgentState::Done);
    assert_eq!(
        confirms, 1,
        "without pointer tracking only the state-changing typing needs the user"
    );

    let rows = agent.ledger().store().rows("run-e2e-1").unwrap();
    assert_eq!(rows.len(), 3, "three tool calls, three ledger rows");
    assert!(
        rows.iter().all(|r| r.outcome.is_some()),
        "every row was completed after execution"
    );
    assert_eq!(rows[1].class, PolicyClass::Confirm);
    verify_chain(&rows).unwrap();
    verify_chain_to(&rows, &agent.ledger().head()).unwrap();
}

#[tokio::test]
async fn editing_a_finished_run_breaks_verification() {
    let provider = ScriptedProvider {
        script: Mutex::new(VecDeque::from([
            ToolCall::Observe,
            ToolCall::Done {
                summary: "nothing to do".into(),
            },
        ])),
    };
    let mut agent = AgentLoop::new(
        "run-e2e-2".into(),
        "look".into(),
        Ledger::new(InMemoryStore::default()),
        PolicyFile::load_bundled().unwrap(),
        provider,
        AgentLoopLimits {
            max_steps: 30,
            max_wall_seconds: 180,
            max_consecutive_failures: 5,
            max_ask_user_calls: 3,
        },
        ctx(),
    );
    for _ in 0..6 {
        let report = agent.run_step().await.unwrap();
        if let Some(call) = report.execute {
            agent.record_outcome(Ok(call.name().to_string())).unwrap();
        }
        if agent.state() == AgentState::Done {
            break;
        }
    }
    let mut rows = agent.ledger().store().rows("run-e2e-2").unwrap();
    verify_chain(&rows).unwrap();
    rows[0].outcome = Some("forged".into());
    assert!(verify_chain(&rows).is_err());
}
