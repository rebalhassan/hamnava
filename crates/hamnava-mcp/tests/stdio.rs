#![cfg(feature = "test-server")]
use hamnava_mcp::{McpClient, McpError, ServerSpec};
use std::time::Duration;
fn spec(mode: &str) -> ServerSpec {
    ServerSpec {
        name: "fixture".into(),
        command: env!("CARGO_BIN_EXE_fake-mcp-server").into(),
        args: vec![],
        env: vec![("FAKE_MODE".into(), mode.into())],
    }
}
#[tokio::test]
async fn lists_and_calls_echo() {
    let client = McpClient::start(&spec(""), Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(
        client.list_tools(Duration::from_secs(1)).await.unwrap()[0].name,
        "echo"
    );
    let result = client
        .call_tool(
            "echo",
            serde_json::json!({"text":"hi"}),
            Duration::from_secs(1),
        )
        .await
        .unwrap();
    assert_eq!(result.text, "hi");
    assert!(!result.is_error);
    client.shutdown().await;
}
#[tokio::test]
async fn hanging_call_times_out_and_client_survives() {
    let client = McpClient::start(&spec("hang_on_call"), Duration::from_secs(2))
        .await
        .unwrap();
    assert!(matches!(
        client
            .call_tool("echo", serde_json::json!({}), Duration::from_millis(20))
            .await,
        Err(McpError::Timeout(_))
    ));
    assert!(!client
        .list_tools(Duration::from_secs(1))
        .await
        .unwrap()
        .is_empty());
    client.shutdown().await;
}
#[tokio::test]
async fn startup_crash_returns_redacted_stderr() {
    let mut spec = spec("crash");
    spec.env.push(("TOKEN".into(), "s3cret-value".into()));
    match McpClient::start(&spec, Duration::from_secs(5)).await {
        Err(McpError::Exited(output)) => {
            assert!(output.contains("Error: boom"), "{output}");
            assert!(!output.contains("s3cret-value"), "{output}");
        }
        other => panic!("expected Exited, got {:?}", other.err()),
    }
}

#[tokio::test]
async fn non_json_stdout_lines_are_skipped() {
    let client = McpClient::start(&spec("banner"), Duration::from_secs(2))
        .await
        .expect("a banner line must not break startup");
    assert!(!client
        .list_tools(Duration::from_secs(2))
        .await
        .expect("tools")
        .is_empty());
    client.shutdown().await;
}

#[tokio::test]
async fn older_supported_protocol_version_is_accepted() {
    let client = McpClient::start(&spec("old_protocol"), Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(
        client.list_tools(Duration::from_secs(1)).await.unwrap()[0].name,
        "echo"
    );
    client.shutdown().await;
}
#[tokio::test]
async fn unknown_protocol_version_is_rejected() {
    assert!(
        matches!(McpClient::start(&spec("future_protocol"),Duration::from_secs(2)).await,Err(McpError::Protocol(message)) if message == "unsupported protocol version")
    );
}
#[tokio::test]
async fn oversized_line_is_rejected() {
    assert!(
        matches!(McpClient::start(&spec("huge_line"),Duration::from_secs(2)).await,Err(McpError::Protocol(message)) if message == "message too large")
    );
}
#[tokio::test]
async fn missing_command_is_spawn_error() {
    let mut spec = spec("");
    spec.command = "definitely-not-a-hamnava-binary".into();
    assert!(matches!(
        McpClient::start(&spec, Duration::from_secs(1)).await,
        Err(McpError::Spawn(_))
    ));
}
#[tokio::test]
async fn tool_error_flag_is_preserved() {
    let client = McpClient::start(&spec("tool_error"), Duration::from_secs(2))
        .await
        .unwrap();
    assert!(
        client
            .call_tool("echo", serde_json::json!({}), Duration::from_secs(1))
            .await
            .unwrap()
            .is_error
    );
    client.shutdown().await;
}
#[cfg(target_os = "linux")]
#[tokio::test]
async fn dropping_client_kills_server() {
    let client = McpClient::start(&spec(""), Duration::from_secs(2))
        .await
        .unwrap();
    let pid = client.process_id().unwrap();
    drop(client);
    tokio::time::timeout(Duration::from_secs(1), async {
        while std::path::Path::new(&format!("/proc/{pid}")).exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}
