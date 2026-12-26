//! Connected apps show the model one line until a task needs them.
use serde_json::json;

use super::*;
use crate::schema::{McpToolRegistry, RegisteredMcpTool, OPEN_APP};

/// Plans `calls` in order and keeps the tool names each plan was offered.
struct Watching {
    script: ScriptedProvider,
    offered: std::sync::Arc<Mutex<Vec<Vec<String>>>>,
    max_context: Option<u32>,
}

#[async_trait]
impl AgentProvider for Watching {
    async fn plan(&self, prompt: &str, schema: &[ToolSchema]) -> Result<PlannedCall, AgentError> {
        let names = schema.iter().map(|tool| tool.name.clone());
        let apps = names.filter(|name| name.starts_with("mcp__")).collect();
        self.offered.lock().unwrap().push(apps);
        self.script.plan(prompt, schema).await
    }

    fn max_context(&self) -> Option<u32> {
        self.max_context
    }
}

fn registry() -> McpToolRegistry {
    let tool = |server: &str, tool: &str, auto| RegisteredMcpTool {
        server: server.into(),
        tool: tool.into(),
        description: "x".repeat(4000),
        input_schema: json!({"type":"object"}),
        auto,
    };
    McpToolRegistry::new(vec![
        tool("Notion", "search", true),
        tool("Notion", "edit", false),
        tool("own", "echo", false),
    ])
    .with_app("Notion", "look something up, edit a page")
}

fn app_call(tool: &str) -> ToolCall {
    ToolCall::Mcp {
        server: "Notion".into(),
        tool: tool.into(),
        arguments: json!({"page": "guessed"}),
    }
}

type Offered = std::sync::Arc<Mutex<Vec<Vec<String>>>>;

fn run(
    calls: Vec<ToolCall>,
    max_context: Option<u32>,
) -> (AgentLoop<InMemoryStore, Watching>, Offered) {
    let offered = Offered::default();
    let provider = Watching {
        script: ScriptedProvider::new(calls),
        offered: offered.clone(),
        max_context,
    };
    let agent = agent(provider, limits()).with_mcp_registry(registry());
    (agent, offered)
}

const FOLDED: [&str; 2] = ["mcp__Notion__open_app", "mcp__own__echo"];

#[tokio::test]
async fn an_app_shows_its_actions_only_after_it_is_opened() {
    let (mut agent, offered) = run(vec![app_call(OPEN_APP), app_call("search")], None);
    let opened = agent.run_step().await.unwrap();
    assert!(opened.execute.is_none() && opened.confirm.is_none());
    assert_eq!(opened.state, AgentState::Planning);
    let used = agent.run_step().await.unwrap();
    assert_eq!(used.execute, Some(app_call("search")));
    let offered = offered.lock().unwrap();
    assert_eq!(offered[0], FOLDED);
    assert_eq!(
        offered[1],
        ["mcp__Notion__edit", "mcp__Notion__search", "mcp__own__echo"]
    );
}

#[tokio::test]
async fn a_guessed_action_opens_the_app_and_does_not_run() {
    for guess in ["search", "edit"] {
        let (mut agent, _) = run(vec![app_call(guess), app_call(guess)], None);
        let report = agent.run_step().await.unwrap();
        assert!(report.execute.is_none() && report.confirm.is_none());
        let rows = agent.ledger().store().rows("run-1").unwrap();
        assert_eq!(rows[0].tool_call.name(), "mcp__Notion__open_app");
        let report = agent.run_step().await.unwrap();
        assert_eq!(report.execute.is_some(), guess == "search");
        assert_eq!(report.confirm.is_some(), guess == "edit");
    }
}

#[tokio::test]
async fn opening_twice_asks_nobody_and_runs_nothing() {
    let (mut agent, _) = run(vec![app_call(OPEN_APP), app_call(OPEN_APP)], None);
    for _ in 0..2 {
        let report = agent.run_step().await.unwrap();
        assert_eq!(report.state, AgentState::Planning);
        assert!(report.execute.is_none() && report.confirm.is_none());
    }
}

#[tokio::test]
async fn an_app_too_big_for_the_model_stays_closed_and_says_why() {
    // About 2,000 tokens of actions: over half of 3,000, under half of 8,192.
    let (mut agent, offered) = run(vec![app_call(OPEN_APP), app_call("search")], Some(3000));
    for _ in 0..2 {
        let report = agent.run_step().await.unwrap();
        assert!(report.execute.is_none() && report.confirm.is_none());
    }
    assert!(agent
        .last_failure()
        .unwrap()
        .contains("too small to use Notion"));
    assert_eq!(offered.lock().unwrap()[1], FOLDED);

    let (mut agent, offered) = run(vec![app_call(OPEN_APP), app_call("search")], Some(8192));
    agent.run_step().await.unwrap();
    agent.run_step().await.unwrap();
    assert_eq!(offered.lock().unwrap()[1].len(), 3);
}

#[test]
fn the_closed_line_names_the_actions_and_parses() {
    let registry = registry();
    let line = registry.schemas().remove(0);
    assert!(line.description.contains("look something up, edit a page"));
    assert!(line.description.len() < 400);
    assert_eq!(
        registry.resolve("mcp__Notion__open_app"),
        Some(("Notion", OPEN_APP))
    );
    assert_eq!(registry.resolve("mcp__own__open_app"), None);
}

#[test]
fn an_app_without_usable_actions_is_not_offered() {
    let registry = McpToolRegistry::new(Vec::new()).with_app("Notion", "edit a page");
    assert!(registry.schemas().is_empty());
}
