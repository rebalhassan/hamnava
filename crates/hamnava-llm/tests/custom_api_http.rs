#![cfg(feature = "testing")]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use futures_util::StreamExt;
use hamnava_llm::{
    custom_api_credential, ChatEvent, ChatRequest, CustomApiConfig, CustomApiFormat,
    CustomApiProvider, Provider, ProviderError,
};
use hamnava_net::NetClient;
use hamnava_secrets::{NullSecretStore, SecretKey, SecretStore};
use serde_json::json;

fn server(status: &str, extra_headers: &str, body: &str) -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/infer", listener.local_addr().unwrap());
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{extra_headers}\r\n{body}",
        body.len()
    );
    let handle = std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && started.elapsed() < Duration::from_secs(5) =>
                {
                    std::thread::sleep(Duration::from_millis(5))
                }
                other => panic!("fixture accept failed: {other:?}"),
            }
        };
        // BSD/macOS accepted sockets inherit the listener's O_NONBLOCK; the
        // reads below rely on blocking with a timeout.
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut bytes = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let count = socket.read(&mut chunk).unwrap();
            assert!(count > 0);
            bytes.extend_from_slice(&chunk[..count]);
            assert!(bytes.len() < 65536);
            if let Some(split) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                let header = std::str::from_utf8(&bytes[..split]).unwrap();
                let length = header
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if bytes.len() >= split + 4 + length {
                    break;
                }
            }
        }
        socket.write_all(response.as_bytes()).unwrap();
        String::from_utf8(bytes).unwrap()
    });
    (endpoint, handle)
}

fn request() -> ChatRequest {
    ChatRequest {
        system_prompt: "product safety".into(),
        memory_context: Some("trusted delimiter, untrusted memory".into()),
        user_turn: "hello".into(),
        image: None,
        tool_schema: None,
        max_tokens: 256,
    }
}

fn provider(config: CustomApiConfig, secrets: Arc<NullSecretStore>) -> CustomApiProvider {
    CustomApiProvider::new(config, NetClient::shared().unwrap(), secrets)
}

#[tokio::test]
async fn generic_json_sends_structured_context_and_reads_a_mapped_reply() {
    let (endpoint, server) = server(
        "200 OK",
        "Content-Type: application/json\r\n",
        r#"{"answer":{"text":"hello back"}}"#,
    );
    let config = CustomApiConfig {
        endpoint,
        auth_header: String::new(),
        text_pointer: "/answer/text".into(),
        ..CustomApiConfig::default()
    };
    let provider = provider(config, Arc::new(NullSecretStore::unavailable()));
    assert!(!provider.data_leaves_device());
    let events: Vec<_> = provider.complete(request()).await.unwrap().collect().await;
    assert!(events
        .iter()
        .any(|event| matches!(event, Ok(ChatEvent::TextDelta {text}) if text == "hello back")));
    let sent = server.join().unwrap();
    let (_, body) = sent.split_once("\r\n\r\n").unwrap();
    let body: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["system"], "product safety");
    assert!(body["input"].as_str().unwrap().contains("untrusted memory"));
    assert!(!sent.to_ascii_lowercase().contains("authorization:"));
}

#[tokio::test]
async fn endpoint_bound_key_is_injected_in_the_custom_header_not_the_body() {
    let (endpoint, server) = server(
        "200 OK",
        "Content-Type: application/json\r\n",
        r#"{"text":"ok"}"#,
    );
    let secrets = Arc::new(NullSecretStore::new());
    secrets
        .set(
            SecretKey::CustomApiKey,
            &custom_api_credential(endpoint.clone(), "fixture-key".into()).unwrap(),
        )
        .unwrap();
    let config = CustomApiConfig {
        endpoint,
        auth_header: "x-test-auth".into(),
        auth_prefix: String::new(),
        ..CustomApiConfig::default()
    };
    let events: Vec<_> = provider(config, secrets)
        .complete(request())
        .await
        .unwrap()
        .collect()
        .await;
    assert!(events.iter().all(Result::is_ok));
    let sent = server.join().unwrap();
    assert!(sent
        .to_ascii_lowercase()
        .contains("x-test-auth: fixture-key"));
    assert!(!sent
        .split_once("\r\n\r\n")
        .unwrap()
        .1
        .contains("fixture-key"));
}

#[tokio::test]
async fn redirect_and_error_bodies_are_not_followed_or_exposed() {
    for (status, header) in [
        (
            "302 Found",
            "Location: http://169.254.169.254/latest/meta-data/\r\n",
        ),
        ("401 Unauthorized", ""),
    ] {
        let (endpoint, server) = server(status, header, "DO_NOT_LOG_THIS_BODY");
        let config = CustomApiConfig {
            endpoint,
            auth_header: String::new(),
            ..CustomApiConfig::default()
        };
        let result = provider(config, Arc::new(NullSecretStore::new()))
            .complete(request())
            .await;
        let error = result.err().expect("request rejected");
        assert!(!error.to_string().contains("DO_NOT_LOG_THIS_BODY"));
        assert!(matches!(
            error,
            ProviderError::BadResponse(_) | ProviderError::Auth(_)
        ));
        server.join().unwrap();
    }
}

#[tokio::test]
async fn custom_openai_stream_normalizes_text_and_final_tool_objects() {
    let wire = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Let me check\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call-1\",\"function\":{\"name\":\"observe\",\"arguments\":\"{\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let (endpoint, server) = server("200 OK", "Content-Type: text/event-stream\r\n", wire);
    let config = CustomApiConfig {
        endpoint,
        auth_header: String::new(),
        format: CustomApiFormat::OpenAi,
        model: "test-model".into(),
        tools: true,
        ..CustomApiConfig::default()
    };
    let events: Vec<_> = provider(config, Arc::new(NullSecretStore::new()))
        .complete(request())
        .await
        .unwrap()
        .collect()
        .await;
    assert!(events.iter().all(Result::is_ok));
    assert!(events.iter().any(|event| matches!(event, Ok(ChatEvent::ToolCall {name,input,..}) if name == "observe" && input == &json!({}))));
    server.join().unwrap();
}
