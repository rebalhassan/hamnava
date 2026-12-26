#![cfg(feature = "testing")]

//! Chat and agent-style completions through the real compatible HTTP transport.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use hamnava_llm::{
    ChatEvent, ChatRequest, ImagePayload, OpenAiCompatProvider, Provider, ProviderError,
    StopReason, ToolDef,
};
use hamnava_net::{NetClient, NetPolicy};
use hamnava_secrets::{NullSecretStore, Secret, SecretKey, SecretStore};
use serde_json::{json, Value};

const TEXT_STREAM: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"},\"finish_reason\":null}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
const TOOL_STREAM: &str = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"observe\",\"arguments\":\"{}\"}}]},\"finish_reason\":null}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n";
const TOKEN_REJECTION: &str = r#"{"error":{"message":"Unsupported parameter: 'max_tokens' is not supported with this model. Use 'max_completion_tokens' instead.","type":"invalid_request_error","param":"max_tokens","code":"unsupported_parameter"}}"#;

fn server(responses: Vec<(u16, &'static str)>) -> (String, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for (status, body) in responses {
            let started = Instant::now();
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if started.elapsed() >= Duration::from_secs(5) {
                            return requests;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    other => panic!("fixture accept failed: {other:?}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut chunk = [0; 4096];
            loop {
                let count = socket.read(&mut chunk).unwrap();
                assert!(count > 0, "request ended before its body");
                request.extend_from_slice(&chunk[..count]);
                assert!(request.len() < 65536);
                if let Some(split) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                    let headers = std::str::from_utf8(&request[..split]).unwrap();
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|value| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    if request.len() >= split + 4 + length {
                        break;
                    }
                }
            }
            let content_type = if status == 200 {
                "text/event-stream"
            } else {
                "application/json"
            };
            let response = format!(
                "HTTP/1.1 {status} Fixture\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len(),
            );
            socket.write_all(response.as_bytes()).unwrap();
            requests.push(String::from_utf8(request).unwrap());
        }
        requests
    });
    (base_url, handle)
}

fn provider(base_url: String) -> OpenAiCompatProvider {
    let secrets = Arc::new(NullSecretStore::new());
    secrets
        .set(SecretKey::OpenAiApiKey, &Secret::new("fixture-key".into()))
        .unwrap();
    OpenAiCompatProvider::new(
        base_url.clone(),
        "gpt-5.1".into(),
        false,
        Arc::new(NetClient::new().unwrap()),
        Arc::new(NetPolicy::new(Some(&base_url)).unwrap()),
        secrets,
    )
}

fn request(agent: bool) -> ChatRequest {
    ChatRequest {
        system_prompt: "product-owned prompt".into(),
        memory_context: Some("trusted memory framing".into()),
        user_turn: "hello".into(),
        image: agent.then(|| ImagePayload {
            jpeg_bytes: vec![255, 216, 255, 217],
            width: 32,
            height: 32,
        }),
        tool_schema: agent.then(|| {
            vec![ToolDef {
                name: "observe".into(),
                description: "Observe the screen".into(),
                input_schema: json!({"type":"object","properties":{}}),
            }]
        }),
        max_tokens: 2048,
    }
}

fn bodies(requests: &[String]) -> Vec<Value> {
    requests
        .iter()
        .map(|request| {
            let (headers, body) = request.split_once("\r\n\r\n").unwrap();
            assert!(headers.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
            assert!(headers
                .to_ascii_lowercase()
                .contains("authorization: bearer fixture-key"));
            assert!(!body.contains("fixture-key"));
            serde_json::from_str(body).unwrap()
        })
        .collect()
}

#[tokio::test]
async fn chat_retries_unsupported_token_parameter_before_streaming() {
    let (base_url, server) = server(vec![(400, TOKEN_REJECTION), (200, TEXT_STREAM)]);
    let result = provider(base_url).complete(request(false)).await;
    let requests = server.join().unwrap();
    let events: Vec<_> = result.expect("token fallback succeeds").collect().await;
    assert!(events
        .iter()
        .any(|event| matches!(event, Ok(ChatEvent::TextDelta { text }) if text == "Hello")));
    assert!(events.iter().any(|event| matches!(
        event,
        Ok(ChatEvent::Done {
            stop_reason: StopReason::EndTurn
        })
    )));
    let bodies = bodies(&requests);
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0]["max_tokens"], 2048);
    assert!(bodies[0].get("max_completion_tokens").is_none());
    assert_eq!(bodies[1]["max_completion_tokens"], 2048);
    assert!(bodies[1].get("max_tokens").is_none());
    assert_eq!(bodies[0]["messages"], bodies[1]["messages"]);
    assert_eq!(bodies[1]["stream"], true);
    assert!(bodies[1].get("tools").is_none());
}

#[tokio::test]
async fn agent_style_request_preserves_tools_and_screenshot_on_token_fallback() {
    let (base_url, server) = server(vec![(400, TOKEN_REJECTION), (200, TOOL_STREAM)]);
    // Pasting the full endpoint must still target it exactly once on both attempts.
    let result = provider(format!("{base_url}/chat/completions/"))
        .complete(request(true))
        .await;
    let requests = server.join().unwrap();
    let events: Vec<_> = result
        .expect("agent-style fallback succeeds")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(event,
        Ok(ChatEvent::ToolCall { id, name, input }) if id == "call_1" && name == "observe" && input == &json!({})
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        Ok(ChatEvent::Done {
            stop_reason: StopReason::ToolUse
        })
    )));
    let bodies = bodies(&requests);
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[1]["max_completion_tokens"], 2048);
    assert_eq!(bodies[1]["messages"], bodies[0]["messages"]);
    assert_eq!(bodies[1]["tools"], bodies[0]["tools"]);
    assert_eq!(bodies[1]["tools"][0]["function"]["name"], "observe");
    assert_eq!(bodies[1]["messages"][1]["content"][1]["type"], "image_url");
}

#[tokio::test]
async fn legacy_compatible_endpoint_keeps_max_tokens_without_retry() {
    let (base_url, server) = server(vec![(200, TEXT_STREAM)]);
    let result = provider(base_url).complete(request(false)).await;
    let requests = server.join().unwrap();
    let events: Vec<_> = result.unwrap().collect().await;
    assert!(events.iter().all(Result::is_ok));
    let bodies = bodies(&requests);
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["max_tokens"], 2048);
    assert!(bodies[0].get("max_completion_tokens").is_none());
}

#[tokio::test]
async fn token_parameter_fallback_is_attempted_only_once() {
    let (base_url, server) = server(vec![(400, TOKEN_REJECTION), (400, TOKEN_REJECTION)]);
    let result = provider(base_url).complete(request(true)).await;
    let requests = server.join().unwrap();
    assert!(matches!(result, Err(ProviderError::BadResponse(_))));
    assert_eq!(requests.len(), 2);
}

#[tokio::test]
async fn partial_stream_failure_is_never_replayed() {
    let broken_stream =
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: not-json\n\n";
    let (base_url, server) = server(vec![(200, broken_stream)]);
    let result = provider(base_url).complete(request(true)).await;
    let requests = server.join().unwrap();
    let events: Vec<_> = result.unwrap().collect().await;
    assert!(events
        .iter()
        .any(|event| matches!(event, Ok(ChatEvent::TextDelta { text }) if text == "Hello")));
    assert!(events.iter().any(Result::is_err));
    assert_eq!(requests.len(), 1);
}

#[tokio::test]
async fn auth_quota_context_and_other_errors_do_not_trigger_token_fallback() {
    for (status, body) in [
        (401, TOKEN_REJECTION),
        (403, TOKEN_REJECTION),
        (429, TOKEN_REJECTION),
        (500, TOKEN_REJECTION),
        (
            400,
            r#"{"error":{"param":"max_tokens","code":"context_length_exceeded","message":"Maximum context length exceeded"}}"#,
        ),
        (
            400,
            r#"{"error":{"param":"temperature","code":"unsupported_parameter","message":"Unsupported parameter temperature"}}"#,
        ),
    ] {
        let (base_url, server) = server(vec![(status, body)]);
        let result = provider(base_url).complete(request(false)).await;
        let requests = server.join().unwrap();
        match (status, body) {
            (401 | 403, _) => assert!(matches!(result, Err(ProviderError::Auth(_)))),
            (429, _) => assert!(matches!(result, Err(ProviderError::RateLimit { .. }))),
            (400, body) if body.contains("context_length_exceeded") => {
                assert!(matches!(result, Err(ProviderError::ContextTooLong)));
            }
            _ => assert!(matches!(result, Err(ProviderError::BadResponse(_)))),
        }
        assert_eq!(requests.len(), 1);
    }
}

const RESPONSES_HINT: &str = r#"{"error":{"message":"Function tools with reasoning_effort are not supported for gpt-6.2-sol in /v1/chat/completions. To use function tools, use /v1/responses or set reasoning_effort to 'none'.","type":"invalid_request_error","param":"reasoning_effort","code":null}}"#;
const RESPONSES_TOOL_STREAM: &str = "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"observe\",\"arguments\":\"{}\"}}\n\nevent: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":5,\"output_tokens\":2}}}\n\n";

#[tokio::test]
async fn tool_request_moves_to_responses_api_when_chat_completions_asks() {
    let (base_url, server) = server(vec![
        (400, RESPONSES_HINT),
        (200, RESPONSES_TOOL_STREAM),
        (200, RESPONSES_TOOL_STREAM),
    ]);
    let provider = provider(base_url);
    for _ in 0..2 {
        let events: Vec<_> = provider
            .complete(request(true))
            .await
            .expect("the Responses API carries the tool request")
            .collect()
            .await;
        assert!(events.iter().any(|event| matches!(event,
            Ok(ChatEvent::ToolCall { id, name, .. }) if id == "call_1" && name == "observe"
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            Ok(ChatEvent::Done {
                stop_reason: StopReason::ToolUse
            })
        )));
    }
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests[0].starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
    // The switch is remembered: the second run goes straight to the Responses API.
    for request in &requests[1..] {
        assert!(request.starts_with("POST /v1/responses HTTP/1.1\r\n"));
        let (_, body) = request.split_once("\r\n\r\n").unwrap();
        let body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["instructions"], "product-owned prompt");
        assert_eq!(body["tools"][0]["name"], "observe");
        assert_eq!(body["input"][0]["content"][1]["type"], "input_image");
        assert_eq!(body["max_output_tokens"], 2048);
    }
}

#[tokio::test]
async fn a_chosen_thinking_level_is_sent_with_room_to_think() {
    for (effort, limit) in [("none", 2048), ("low", 2048), ("high", 18_048)] {
        let (base_url, server) = server(vec![(200, TEXT_STREAM)]);
        let result = provider(base_url)
            .with_effort(Some(effort))
            .complete(request(false))
            .await;
        let requests = server.join().unwrap();
        assert!(result.is_ok());
        let body = &bodies(&requests)[0];
        assert_eq!(body["reasoning_effort"], effort);
        assert_eq!(body["max_tokens"], limit);
    }
}

#[tokio::test]
async fn a_server_that_refuses_the_thinking_level_still_answers() {
    const REFUSED: &str =
        r#"{"error":{"message":"Extra inputs are not permitted: reasoning_effort"}}"#;
    let (base_url, server) = server(vec![(422, REFUSED), (200, TEXT_STREAM)]);
    let result = provider(base_url)
        .with_effort(Some("high"))
        .complete(request(false))
        .await;
    let requests = server.join().unwrap();
    assert!(result.is_ok());
    let bodies = bodies(&requests);
    assert_eq!(bodies.len(), 2);
    assert!(bodies[1].get("reasoning_effort").is_none());
    assert_eq!(bodies[1]["max_tokens"], 2048);
}
