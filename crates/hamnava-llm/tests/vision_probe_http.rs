//! Exercises the public screenshot probe through the real HTTP transport.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hamnava_llm::{probe_image_support, ModelCatalogSource};
use hamnava_net::NetClient;
use hamnava_secrets::Secret;
use serde_json::Value;

#[tokio::test]
async fn openai_probe_reaches_http_endpoint_and_composes_bounded_fallbacks() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let responses = [
            (
                "400 Bad Request",
                r#"{"error":{"param":"max_tokens","message":"Unsupported parameter: max_tokens. Use max_completion_tokens instead."}}"#,
            ),
            (
                "400 Bad Request",
                r#"{"error":{"param":"reasoning_effort","message":"Unsupported value: reasoning_effort none"}}"#,
            ),
            (
                "200 OK",
                r#"{"choices":[{"message":{"content":null},"finish_reason":"length"}]}"#,
            ),
            (
                "200 OK",
                r#"{"choices":[{"message":{"content":"A gray square."},"finish_reason":"stop"}]}"#,
            ),
        ];
        let mut requests = Vec::new();
        for (status, body) in responses {
            let started = Instant::now();
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && started.elapsed() < Duration::from_secs(5) =>
                    {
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
                assert!(request.len() < 65536, "probe request is bounded");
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
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len(),
            );
            socket.write_all(response.as_bytes()).unwrap();
            requests.push(String::from_utf8(request).unwrap());
        }
        requests
    });

    let result = probe_image_support(
        ModelCatalogSource::OpenAiCompat { base_url },
        "gpt-5.1".into(),
        Some(Secret::new("fixture-key".into())),
        Arc::new(NetClient::new().unwrap()),
    )
    .await;
    // Always collect the server thread, including when the probe fails early.
    let requests = server.join().unwrap();
    result.expect("the real transport completes token, reasoning, and output-budget retries");
    assert_eq!(requests.len(), 4);
    let bodies: Vec<Value> = requests
        .iter()
        .map(|request| {
            let (headers, body) = request.split_once("\r\n\r\n").unwrap();
            assert!(headers.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
            assert!(headers
                .to_ascii_lowercase()
                .contains("authorization: bearer fixture-key"));
            assert!(!body.contains("fixture-key"));
            let value: Value = serde_json::from_str(body).unwrap();
            assert_eq!(value["model"], "gpt-5.1");
            assert_eq!(value["stream"], false);
            assert_eq!(value["messages"].as_array().unwrap().len(), 1);
            assert!(value["messages"][0]["content"][1]["image_url"]["url"]
                .as_str()
                .unwrap()
                .starts_with("data:image/jpeg;base64,"));
            value
        })
        .collect();
    assert_eq!(bodies[0]["max_tokens"], 256);
    assert!(bodies[0].get("max_completion_tokens").is_none());
    assert_eq!(bodies[1]["max_completion_tokens"], 256);
    assert!(bodies[1].get("max_tokens").is_none());
    assert_eq!(bodies[1]["reasoning_effort"], "none");
    assert!(bodies[2].get("reasoning_effort").is_none());
    assert_eq!(bodies[2]["max_completion_tokens"], 256);
    assert_eq!(bodies[3]["max_completion_tokens"], 1024);
    assert!(bodies[3].get("reasoning_effort").is_none());
}
