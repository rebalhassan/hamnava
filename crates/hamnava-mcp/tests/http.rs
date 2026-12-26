#![cfg(feature = "test-server")]
use hamnava_mcp::{
    fixture::{mcp_reply, HttpFixture, Reply},
    Connection, HttpClient, McpError,
};
use serde_json::json;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(5);

async fn connect(origin: &str) -> Result<Connection, McpError> {
    HttpClient::connect(&format!("{origin}/mcp"), None, WAIT)
        .await
        .map(Connection::from)
}

#[tokio::test]
async fn http_lists_and_calls_echo() {
    let server = HttpFixture::start(|_, request| mcp_reply(request, &["echo"], false))
        .await
        .unwrap();
    let client = connect(&server.origin).await.unwrap();
    assert_eq!(client.list_tools(WAIT).await.unwrap()[0].name, "echo");
    let result = client
        .call_tool("echo", json!({"text": "hi"}), WAIT)
        .await
        .unwrap();
    assert_eq!(result.text, "hi");
    assert!(!result.is_error);
    client.shutdown().await;
}

#[tokio::test]
async fn http_reads_an_event_stream_reply() {
    let server = HttpFixture::start(|_, request| mcp_reply(request, &["echo"], true))
        .await
        .unwrap();
    let client = connect(&server.origin).await.unwrap();
    assert_eq!(client.list_tools(WAIT).await.unwrap()[0].name, "echo");
    let result = client
        .call_tool("echo", json!({"text": "hi"}), WAIT)
        .await
        .unwrap();
    assert_eq!(result.text, "hi");
}

#[tokio::test]
async fn refused_port_is_unreachable_quickly() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let start = Instant::now();
    assert!(matches!(connect(&origin).await, Err(McpError::Unreachable)));
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn unauthorized_is_sign_in_required() {
    let server = HttpFixture::start(|_, _| {
        Reply::status(401).header("www-authenticate", "Bearer realm=\"OAuth\"")
    })
    .await
    .unwrap();
    assert!(matches!(
        connect(&server.origin).await,
        Err(McpError::SignInRequired)
    ));
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let target = HttpFixture::start(|_, request| mcp_reply(request, &["echo"], false))
        .await
        .unwrap();
    for status in [302, 307] {
        let location = format!("{}/mcp", target.origin);
        let server =
            HttpFixture::start(move |_, _| Reply::status(status).header("location", &location))
                .await
                .unwrap();
        assert!(connect(&server.origin).await.is_err());
        // A same-origin redirect is refused too.
        let server = HttpFixture::start(move |_, request| {
            if request.path == "/mcp" {
                Reply::status(status).header("location", "/moved")
            } else {
                mcp_reply(request, &["echo"], false)
            }
        })
        .await
        .unwrap();
        assert!(connect(&server.origin).await.is_err());
        assert!(server.requests().iter().all(|r| r.path == "/mcp"));
    }
    assert!(target.requests().is_empty());
}

#[tokio::test]
async fn slow_call_times_out() {
    let server = HttpFixture::start(|_, request| {
        if request.body.contains("tools/call") {
            Reply::hang()
        } else {
            mcp_reply(request, &["echo"], false)
        }
    })
    .await
    .unwrap();
    let client = connect(&server.origin).await.unwrap();
    let result = client
        .call_tool("echo", json!({}), Duration::from_millis(100))
        .await;
    assert!(matches!(result, Err(McpError::Timeout(_))));
}

#[tokio::test]
async fn non_text_content_is_described() {
    let server = HttpFixture::start(|_, request| {
        if request.body.contains("tools/call") {
            let id =
                serde_json::from_str::<serde_json::Value>(&request.body).unwrap()["id"].clone();
            Reply::json(
                200,
                &json!({"jsonrpc":"2.0","id":id,"result":{"content":[
                {"type":"image","data":"AA==","mimeType":"image/png"}]}}),
            )
        } else {
            mcp_reply(request, &["echo"], false)
        }
    })
    .await
    .unwrap();
    let client = connect(&server.origin).await.unwrap();
    let result = client.call_tool("echo", json!({}), WAIT).await.unwrap();
    assert_eq!(result.text, "[image omitted]");
}
