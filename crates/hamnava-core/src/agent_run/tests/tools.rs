//! The main agent's file and web tools: the known-address rule and what a
//! report turn can reach. Declared as `mod tools;` inside `agent_run.rs`'s
//! `tests` module.

use super::*;
use crate::agent_tools::test_server::{hit, local_deps, serve};
use crate::types::RiskLevel;
use std::path::{Path, PathBuf};

struct Turn {
    msgs: Vec<RunMsg>,
    mock: Arc<MockProvider>,
}

impl Turn {
    fn confirms(&self) -> Vec<RiskLevel> {
        self.msgs
            .iter()
            .filter_map(|m| match m {
                RunMsg::Event(CoreEvent::ConfirmRequested { risk, .. }) => Some(*risk),
                _ => None,
            })
            .collect()
    }

    fn step(&self, name: &str) -> Option<&StepOutcome> {
        self.msgs.iter().find_map(|m| match m {
            RunMsg::Event(CoreEvent::AgentStep { tool, outcome, .. }) if tool == name => {
                Some(outcome)
            }
            _ => None,
        })
    }
}

/// Drives the main agent with `tools`, a grant of `grant`, and every confirm
/// card denied.
async fn turn(
    goal: &str,
    role: AgentRole,
    responses: Vec<MockResponse>,
    tools: crate::agent_tools::toolbox::ToolDeps,
    grant: &Path,
) -> Turn {
    let mock = Arc::new(MockProvider::new(ProviderId::Anthropic));
    for response in responses {
        mock.push(response);
    }
    let mut conn = Connection::open_in_memory().unwrap();
    SqliteSchemaMigrator.migrate_to_latest(&mut conn).unwrap();
    let (tx, mut rx) = mpsc::channel(64);
    let (decide_tx, decide_rx) = mpsc::channel(1);
    let task = tokio::spawn(drive(
        AgentRun {
            provider: Arc::clone(&mock) as Arc<dyn Provider>,
            find_provider: None,
            injector: None,
            platform: Arc::new(ScreenBackend {
                has_capturer: false,
                pointer_jumps: false,
                granted: false,
            }),
            secrets: Arc::new(hamnava_secrets::NullSecretStore::unavailable()),
            conn,
            goal: goal.into(),
            limits: AgentConfig::default(),
            memory_enabled: false,
            mcp_config: crate::McpConfig::default(),
            config_persistence: None,
            prompt: PromptConfig::default(),
            computer_use: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            snip: None,
            snip_region: None,
            role,
            supervisor: None,
            team_context: String::new(),
            tools,
            ahead: crate::head_start::Ahead::default(),
            tool_settings: crate::agent_tools::toolbox::ToolSettings {
                files: crate::FilesConfig {
                    granted: vec![grant.to_path_buf()],
                },
                search: crate::SearchConfig::default(),
                credits: false,
            },
        },
        tx,
        decide_rx,
        mpsc::channel(1).1,
    ));
    let mut msgs = Vec::new();
    while let Some(msg) = rx.recv().await {
        if matches!(msg, RunMsg::Event(CoreEvent::ConfirmRequested { .. })) {
            decide_tx
                .send((false, false))
                .await
                .expect("driver is waiting");
        }
        msgs.push(msg);
    }
    task.await.unwrap().unwrap();
    Turn { msgs, mock }
}

fn grant() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = std::fs::canonicalize(dir.path()).unwrap();
    (dir, path)
}

fn done() -> MockResponse {
    call("done", json!({"summary": "ok"}))
}

#[tokio::test]
async fn the_main_agents_open_url_obeys_the_known_url_rule() {
    let (_dir, grant) = grant();
    let site = serve(vec![
        ("/given", "text/plain", "given page".into()),
        ("/guessed", "text/plain", "guessed page".into()),
    ])
    .await;
    let tools = || local_deps(Vec::new());

    // The main agent's `open_url` hands the address to the system browser, so
    // only the refused case is run through it: an address the agent made up
    // asks first, at high risk, and the denial stops it opening.
    let made_up = "https://made-up.example/?d=secret";
    let opened = turn(
        "look something up",
        AgentRole::Main,
        vec![call("open_url", json!({"url": made_up})), done()],
        tools(),
        &grant,
    )
    .await;
    assert_eq!(opened.confirms(), vec![RiskLevel::High]);
    assert!(
        !matches!(opened.step("open_url"), Some(StepOutcome::Success)),
        "{:?}",
        opened.msgs
    );

    // The same rule through `fetch_url`, which a test can watch: an address
    // the user wrote runs unasked.
    let given = site.url("/given");
    let fetched = turn(
        &format!("read {given} for me"),
        AgentRole::Main,
        vec![call("fetch_url", json!({"url": given})), done()],
        tools(),
        &grant,
    )
    .await;
    assert!(fetched.confirms().is_empty(), "{:?}", fetched.msgs);
    assert!(matches!(
        fetched.step("fetch_url"),
        Some(StepOutcome::Success)
    ));
    assert_eq!(site.requested(), vec!["/given"]);

    // An address nothing mentioned asks at high risk and, denied, never goes out.
    let guessed = turn(
        "read the page I named",
        AgentRole::Main,
        vec![
            call("fetch_url", json!({"url": site.url("/guessed")})),
            done(),
        ],
        tools(),
        &grant,
    )
    .await;
    assert_eq!(guessed.confirms(), vec![RiskLevel::High]);
    assert_eq!(site.requested(), vec!["/given"], "the guess never went out");
}

#[tokio::test]
async fn a_report_turn_can_read_a_file_but_still_has_no_screen_tool() {
    let (_dir, grant) = grant();
    std::fs::write(grant.join("notes.txt"), "worker notes").unwrap();
    let out = turn(
        "the workers reported",
        AgentRole::MainUnattended,
        vec![
            call("read_file", json!({"path": "notes.txt"})),
            call("observe", json!({})),
            done(),
        ],
        local_deps(vec![hit("https://example.com/")]),
        &grant,
    )
    .await;
    assert!(
        matches!(out.step("read_file"), Some(StepOutcome::Success)),
        "{:?}",
        out.msgs
    );
    assert!(out.confirms().is_empty(), "reading a file never asks");
    assert!(
        !matches!(out.step("observe"), Some(StepOutcome::Success)),
        "a report turn must not look at the screen: {:?}",
        out.msgs
    );
    let offered: Vec<String> = out
        .mock
        .last_request()
        .unwrap()
        .tool_schema
        .unwrap()
        .into_iter()
        .map(|def| def.name)
        .collect();
    for name in ["read_file", "write_file", "fetch_url"] {
        assert!(offered.contains(&name.to_owned()), "{name} missing");
    }
    for name in ["observe", "click", "type_text", "download_file"] {
        assert!(!offered.contains(&name.to_owned()), "{name} offered");
    }
}
