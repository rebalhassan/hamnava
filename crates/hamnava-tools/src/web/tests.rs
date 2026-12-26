use super::*;
use crate::error::ToolsError;
use crate::files::PAGE_CHARS;
use crate::net::TestHooks;
use crate::paths::PathGuard;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Serves `(path, content type, body)` triples; anything else is a 404.
async fn serve(
    routes: Vec<(&'static str, &'static str, Vec<u8>)>,
) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let routes = std::sync::Arc::new(routes);
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let routes = std::sync::Arc::clone(&routes);
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut chunk = [0u8; 1024];
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => raw.extend_from_slice(&chunk[..n]),
                    }
                }
                let request = String::from_utf8_lossy(&raw).into_owned();
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                let (status, kind, body) = routes
                    .iter()
                    .find(|(p, _, _)| *p == path)
                    .map_or(("404 Not Found", "text/plain", Vec::new()), |(_, k, b)| {
                        ("200 OK", *k, b.clone())
                    });
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    (addr, handle)
}

fn loopback_ok(ip: IpAddr) -> bool {
    ip.is_loopback() || crate::net::is_public(ip)
}

fn loopback_client() -> WebClient {
    WebClient::with_hooks(TestHooks {
        address_ok: loopback_ok,
        resolve: None,
        timeout: Duration::from_secs(2),
        any_port: true,
    })
    .unwrap()
}

fn fetched(final_url: &str, content_type: &str, body: &[u8]) -> Fetched {
    Fetched {
        final_url: final_url.to_string(),
        content_type: content_type.to_string(),
        body: body.to_vec(),
    }
}

#[test]
fn html_becomes_readable_text_with_absolute_links_and_no_script_content() {
    let html = r#"<html><head><title>T</title><style>.hidden { color: red }</style>
<script>var secret = "SCRIPTBODY";</script></head>
<body><h1>Main Heading</h1><p>Some paragraph text.</p>
<noscript>NOSCRIPTBODY</noscript><template><p>TEMPLATEBODY</p></template>
<a href="/b">relative</a> <a href="https://other.example/x">absolute</a>
<a href="javascript:alert(1)">js</a> <a href="mailto:me@example.com">mail</a>
<a href="/b">again</a></body></html>"#;
    let page = fetched(
        "https://site.example/dir/page",
        "text/html",
        html.as_bytes(),
    );
    let (text, links) = page_text(&page).unwrap();
    assert!(text.contains("Main Heading"), "{text}");
    assert!(text.contains("Some paragraph text."), "{text}");
    for hidden in ["SCRIPTBODY", "color: red", "NOSCRIPTBODY", "TEMPLATEBODY"] {
        assert!(!text.contains(hidden), "{hidden} leaked into {text}");
    }
    assert_eq!(
        links,
        vec![
            "https://site.example/b".to_string(),
            "https://other.example/x".to_string()
        ]
    );
}

#[test]
fn plain_text_and_json_pass_through() {
    let plain = fetched("http://a.example/", "text/plain", b"just words");
    let (text, links) = page_text(&plain).unwrap();
    assert_eq!(text, "just words");
    assert_eq!(links, Vec::<String>::new());

    let json = fetched("http://a.example/", "application/json", br#"{"k": 1}"#);
    let (text, _) = page_text(&json).unwrap();
    assert!(text.contains(r#""k""#), "{text}");

    let latin = fetched("http://a.example/", "text/plain", &[b'a', 0xFF, b'b']);
    let (text, _) = page_text(&latin).unwrap();
    assert!(text.starts_with('a') && text.ends_with('b'), "{text}");
}

#[test]
fn an_image_or_binary_type_is_unsupported() {
    for kind in ["image/png", "application/octet-stream", "application/pdf"] {
        let result = page_text(&fetched("http://a.example/", kind, &[1, 2, 3]));
        assert!(
            matches!(result, Err(ToolsError::Unsupported(_))),
            "{kind} gave {result:?}"
        );
    }
}

#[tokio::test]
async fn fetch_page_pages_the_text_with_offset() {
    let long = "word ".repeat(PAGE_CHARS);
    let (addr, handle) = serve(vec![("/long", "text/plain", long.clone().into_bytes())]).await;
    let client = loopback_client();
    let url = format!("http://{addr}/long");

    let (first, _) = fetch_page(&client, &url, 0).await.unwrap();
    let next = first.next_offset.expect("a long page has a next page");
    assert_eq!(first.total_chars, long.chars().count());
    let (second, _) = fetch_page(&client, &url, next).await.unwrap();
    assert_eq!(
        second.next_offset.is_none(),
        next + second.text.chars().count() >= second.total_chars
    );

    let mut joined = first.text;
    let mut last = second;
    loop {
        joined.push_str(&last.text);
        match last.next_offset {
            Some(n) => {
                last = fetch_page(&client, &url, n).await.unwrap().0;
            }
            None => break,
        }
    }
    assert_eq!(joined, long);
    handle.abort();
}

#[tokio::test]
async fn download_saves_into_the_grant_and_refuses_an_existing_path_or_outside_path() {
    let payload: Vec<u8> = (0u8..=255).collect();
    let (addr, handle) = serve(vec![(
        "/file.bin",
        "application/octet-stream",
        payload.clone(),
    )])
    .await;
    let client = loopback_client();
    let dir = tempfile::tempdir().unwrap();
    let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
    let url = format!("http://{addr}/file.bin");
    let target = dir.path().join("saved.bin");

    let saved = download(&client, &guard, &url, target.to_str().unwrap())
        .await
        .unwrap();
    assert_eq!(std::fs::read(&saved).unwrap(), payload);

    let again = download(&client, &guard, &url, target.to_str().unwrap()).await;
    assert!(
        matches!(again, Err(ToolsError::AlreadyExists)),
        "got {again:?}"
    );

    let outside = tempfile::tempdir().unwrap();
    let elsewhere = outside.path().join("nope.bin");
    let result = download(&client, &guard, &url, elsewhere.to_str().unwrap()).await;
    assert!(
        matches!(result, Err(ToolsError::OutsideGrantedFolders)),
        "got {result:?}"
    );
    assert!(!elsewhere.exists());
    handle.abort();
}
