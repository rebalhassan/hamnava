use super::*;
use crate::error::ToolsError;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

struct Server {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<String>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl Server {
    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn recorded(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

/// Answers every request with the same status and JSON-ish body, and records
/// each raw request (head and body).
async fn serve(status: &'static str, body: String) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let seen = Arc::clone(&seen);
            let body = body.clone();
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut chunk = [0u8; 1024];
                loop {
                    if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&raw[..end]).to_lowercase();
                        let wanted = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if raw.len() >= end + 4 + wanted {
                            break;
                        }
                    }
                    match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => raw.extend_from_slice(&chunk[..n]),
                    }
                }
                seen.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&raw).into_owned());
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    Server {
        addr,
        requests,
        handle,
    }
}

/// An address nothing listens on.
async fn dead_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    format!("http://{addr}")
}

struct FixedAuth;

#[async_trait::async_trait]
impl SearchAuth for FixedAuth {
    async fn bearer(&self) -> Result<Zeroizing<String>, ToolsError> {
        Ok(Zeroizing::new("tok".to_string()))
    }
}

fn tavily(server: &Server) -> TavilySearch {
    TavilySearch::with_endpoint(
        Zeroizing::new("test-key".to_string()),
        format!("{}/search", server.url()),
    )
    .unwrap()
}

fn proxy(server: &Server) -> ProxySearch {
    ProxySearch::new(server.url(), Arc::new(FixedAuth)).unwrap()
}

fn sentence(error: ToolsError) -> String {
    match error {
        ToolsError::Unsupported(text) => text,
        other => panic!("expected Unsupported, got {other:?}"),
    }
}

fn assert_plain(text: &str) {
    assert!(
        text.ends_with('.'),
        "sentence must end with a period: {text}"
    );
}

fn tavily_body(count: usize, snippet: &str) -> String {
    let results: Vec<serde_json::Value> = (0..count)
        .map(|i| {
            serde_json::json!({
                "title": format!("Title {i}"),
                "url": format!("https://example.com/{i}"),
                "content": snippet,
                "score": 0.5,
            })
        })
        .collect();
    serde_json::json!({ "query": "q", "results": results }).to_string()
}

#[tokio::test]
async fn tavily_shaped_response_maps_to_hits() {
    let body = serde_json::json!({
        "query": "rust async",
        "results": [
            {"title": "One", "url": "https://one.example/a", "content": "first snippet", "score": 0.9},
            {"title": "Two", "url": "http://two.example/b", "content": "second snippet", "score": 0.4}
        ],
        "response_time": 0.3
    })
    .to_string();
    let server = serve("200 OK", body).await;

    let hits = tavily(&server).search("rust async").await.unwrap();

    assert_eq!(
        hits,
        vec![
            SearchHit {
                title: "One".to_string(),
                url: "https://one.example/a".to_string(),
                snippet: "first snippet".to_string(),
            },
            SearchHit {
                title: "Two".to_string(),
                url: "http://two.example/b".to_string(),
                snippet: "second snippet".to_string(),
            },
        ]
    );
    let seen = server.recorded();
    assert_eq!(seen.len(), 1);
    let request = &seen[0];
    let lower = request.to_lowercase();
    assert!(request.starts_with("POST "), "{request}");
    assert!(
        lower.contains("authorization: bearer test-key"),
        "{request}"
    );
    let sent = request.split("\r\n\r\n").nth(1).unwrap();
    let json: serde_json::Value = serde_json::from_str(sent).unwrap();
    assert_eq!(json["query"], "rust async");
    assert!(sent.contains("\"max_results\":8"), "{sent}");
    assert_eq!(json["search_depth"], "basic");
}

#[tokio::test]
async fn hits_are_capped_and_snippets_clipped() {
    let long = "é世".repeat(200);
    assert_eq!(long.chars().count(), 400);
    let server = serve("200 OK", tavily_body(12, &long)).await;

    let hits = tavily(&server).search("anything").await.unwrap();

    assert_eq!(hits.len(), MAX_HITS);
    for hit in &hits {
        assert_eq!(hit.snippet.chars().count(), MAX_SNIPPET_CHARS);
        assert!(long.starts_with(&hit.snippet));
    }
}

#[tokio::test]
async fn non_http_urls_are_dropped() {
    let body = serde_json::json!({
        "results": [
            {"title": "js", "url": "javascript:alert(1)", "content": "x", "score": 1.0},
            {"title": "file", "url": "file:///etc/passwd", "content": "x", "score": 1.0},
            {"title": "data", "url": "data:text/html,hi", "content": "x", "score": 1.0},
            {"title": "ok", "url": "https://ok.example/", "content": "fine", "score": 1.0}
        ]
    })
    .to_string();
    let server = serve("200 OK", body).await;

    let hits = tavily(&server).search("q").await.unwrap();

    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].url, "https://ok.example/");
}

#[tokio::test]
async fn a_401_and_a_5xx_map_to_plain_sentences() {
    let denied = serve("401 Unauthorized", r#"{"detail":"private"}"#.to_string()).await;
    let text = sentence(tavily(&denied).search("q").await.unwrap_err());
    assert!(text.to_lowercase().contains("key"), "{text}");
    assert!(!text.contains("private"), "{text}");
    assert_plain(&text);

    let broken = serve("503 Service Unavailable", "oops".to_string()).await;
    let text = sentence(tavily(&broken).search("q").await.unwrap_err());
    assert!(text.to_lowercase().contains("unavailable"), "{text}");
    assert_plain(&text);

    let limited = serve("429 Too Many Requests", "{}".to_string()).await;
    let text = sentence(tavily(&limited).search("q").await.unwrap_err());
    let lower = text.to_lowercase();
    assert!(lower.contains("limit") || lower.contains("busy"), "{text}");
    assert_plain(&text);

    let garbage = serve("200 OK", "<html>not json</html>".to_string()).await;
    let text = sentence(tavily(&garbage).search("q").await.unwrap_err());
    assert!(text.to_lowercase().contains("unavailable"), "{text}");
    assert_plain(&text);

    let wrong_shape = serve("200 OK", r#"{"results":"nope"}"#.to_string()).await;
    let text = sentence(tavily(&wrong_shape).search("q").await.unwrap_err());
    assert!(text.to_lowercase().contains("unavailable"), "{text}");

    let unreachable = TavilySearch::with_endpoint(
        Zeroizing::new("test-key".to_string()),
        format!("{}/search", dead_url().await),
    )
    .unwrap();
    let text = sentence(unreachable.search("q").await.unwrap_err());
    assert!(text.to_lowercase().contains("unavailable"), "{text}");
    assert_plain(&text);
}

#[tokio::test]
async fn proxy_search_sends_the_account_token_and_maps_hits() {
    let body = serde_json::json!({
        "hits": [
            {"title": "A", "url": "https://a.example/", "snippet": "alpha"},
            {"title": "B", "url": "ftp://b.example/", "snippet": "dropped"},
            {"title": "C", "url": "https://c.example/", "snippet": "gamma"}
        ]
    })
    .to_string();
    let server = serve("200 OK", body).await;

    let hits = proxy(&server).search("hello there").await.unwrap();

    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].title, "A");
    assert_eq!(hits[1].snippet, "gamma");
    let seen = server.recorded();
    assert_eq!(seen.len(), 1);
    let request = &seen[0];
    assert!(request.starts_with("POST /search "), "{request}");
    assert!(
        request.to_lowercase().contains("authorization: bearer tok"),
        "{request}"
    );
    let sent = request.split("\r\n\r\n").nth(1).unwrap();
    let json: serde_json::Value = serde_json::from_str(sent).unwrap();
    assert_eq!(json, serde_json::json!({"query": "hello there"}));
}

#[tokio::test]
async fn proxy_402_says_credits_ran_out() {
    let server = serve(
        "402 Payment Required",
        r#"{"type":"error","error":{"type":"credits_exhausted","message":"Out of starter credits."}}"#
            .to_string(),
    )
    .await;
    let text = sentence(proxy(&server).search("q").await.unwrap_err());
    assert!(text.to_lowercase().contains("credits"), "{text}");
    assert_plain(&text);

    let signed_out = serve("401 Unauthorized", "{}".to_string()).await;
    let text = sentence(proxy(&signed_out).search("q").await.unwrap_err());
    assert!(text.to_lowercase().contains("sign in"), "{text}");
    assert_plain(&text);

    let broken = serve("502 Bad Gateway", "{}".to_string()).await;
    let text = sentence(proxy(&broken).search("q").await.unwrap_err());
    assert!(text.to_lowercase().contains("unavailable"), "{text}");
    assert_plain(&text);
}

#[tokio::test]
async fn an_empty_query_makes_no_request() {
    let server = serve("200 OK", tavily_body(1, "x")).await;
    let direct = tavily(&server);
    let via_proxy = proxy(&server);
    for query in ["", "   ", "\n\t "] {
        assert!(matches!(
            direct.search(query).await,
            Err(ToolsError::Unsupported(_))
        ));
        assert!(matches!(
            via_proxy.search(query).await,
            Err(ToolsError::Unsupported(_))
        ));
    }
    assert_eq!(server.recorded().len(), 0);
}

#[tokio::test]
async fn no_key_and_no_credits_is_a_failed_step_with_a_plain_reason_and_the_run_continues() {
    let search = NoSearch;
    let first = sentence(search.search("anything").await.unwrap_err());
    assert_eq!(
        first,
        "Web search needs a Tavily key in Settings, or Hamnava credits."
    );
    // The failure is a value, not a fatal state: the same provider can be
    // called again and answers the same way.
    let second = sentence(search.search("something else").await.unwrap_err());
    assert_eq!(second, first);
}
