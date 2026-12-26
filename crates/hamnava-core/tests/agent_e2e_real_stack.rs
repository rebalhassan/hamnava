//! The same three-step task as `hamnava-agent`'s E2E, but through the
//! production seams: a scripted `MockProvider` streams real `ChatEvent`s
//! through `CoreLlmProviderAdapter`, and the ledger lands in the migrated
//! `SQLCipher` table. The chain must verify against the head stored
//! outside the rows.
use std::sync::Arc;

use hamnava_agent::ledger::{verify_chain, verify_chain_to, Ledger};
use hamnava_agent::policy::rules::PolicyFile;
use hamnava_agent::{
    ledger::LedgerStore, AgentLoop, AgentLoopLimits, AgentState, PolicyContext, TrustLevel,
};
use hamnava_core::agent_wiring::{CoreLlmProviderAdapter, MemoryLedgerStore, ObservationSlot};
use hamnava_llm::testing::{MockProvider, MockResponse};
use hamnava_llm::{ChatEvent, ProviderId, StopReason};
use hamnava_memory::SqliteSchemaMigrator;
use hamnava_platform::ForegroundWindowInfo;

fn tool_call(name: &str, input: serde_json::Value) -> MockResponse {
    MockResponse::Events(vec![
        ChatEvent::ToolCall {
            id: format!("call-{name}"),
            name: name.into(),
            input,
        },
        ChatEvent::Done {
            stop_reason: StopReason::ToolUse,
        },
    ])
}

#[tokio::test]
async fn scripted_task_through_the_production_seams_leaves_a_verifiable_ledger() {
    let mock = MockProvider::new(ProviderId::Ollama);
    // `observe` carries `{}` — what real providers send for no arguments.
    mock.push(tool_call("observe", serde_json::json!({})));
    mock.push(tool_call("type_text", serde_json::json!({"text": "hello"})));
    mock.push(tool_call("done", serde_json::json!({"summary": "typed"})));

    let mut conn = rusqlite::Connection::open_in_memory().expect("in-memory db");
    SqliteSchemaMigrator
        .migrate_to_latest(&mut conn)
        .expect("migrate");

    let mut agent = AgentLoop::new(
        "run-real-1".into(),
        "type a greeting".into(),
        Ledger::new(MemoryLedgerStore::new(conn)),
        PolicyFile::load_bundled().expect("bundled policy"),
        CoreLlmProviderAdapter::new(
            Arc::new(mock),
            "agent system prompt".into(),
            ObservationSlot::default(),
        ),
        AgentLoopLimits {
            max_steps: 30,
            max_wall_seconds: 180,
            max_consecutive_failures: 5,
            max_ask_user_calls: 3,
        },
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
        },
    );

    for _ in 0..12 {
        let mut report = agent.run_step().await.expect("step");
        if report.state == AgentState::AwaitingConfirm {
            report = agent.resolve_confirm(true).expect("confirm");
        }
        if let Some(call) = report.execute {
            agent
                .record_outcome(Ok(call.name().to_string()))
                .expect("outcome");
        }
        if agent.state() == AgentState::Done {
            break;
        }
    }
    assert_eq!(agent.state(), AgentState::Done);

    let store = agent.ledger().store();
    let rows = store.rows("run-real-1").expect("rows");
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r.outcome.is_some()));
    verify_chain(&rows).expect("chain verifies");
    let head = store
        .head("run-real-1")
        .expect("head query")
        .expect("head recorded");
    verify_chain_to(&rows, &head).expect("rows end at the head stored outside the table");
    assert_eq!(head, agent.ledger().head());
}
