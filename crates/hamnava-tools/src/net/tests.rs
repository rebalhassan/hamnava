use super::*;
use crate::error::ToolsError;
use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// One canned answer. `@ADDR@` in a header value becomes the server address.
struct Route {
    path: &'static str,
    status: &'static str,
    headers: Vec<&'static str>,
    body: Vec<u8>,
    delay: Duration,
}

fn route(path: &'static str, status: &'static str, body: &[u8]) -> Route {
    Route {
        path,
        status,
        headers: vec!["Content-Type: text/html"],
        body: body.to_vec(),
        delay: Duration::ZERO,
    }
}

fn redirect(path: &'static str, location: &'static str) -> Route {
    Route {
        path,
        status: "302 Found",
        headers: vec![location],
        body: Vec::new(),
        delay: Duration::ZERO,
    }
}

struct Server {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<String>>>,
    handle: tokio::task::JoinHandle<()>,
}

async fn serve(routes: Vec<Route>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let routes = Arc::new(routes);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let routes = Arc::clone(&routes);
            let seen = Arc::clone(&seen);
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
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                seen.lock().unwrap().push(request);
                let found = routes.iter().find(|r| r.path == path);
                let (status, headers, body, delay) = found.map_or_else(
                    || ("404 Not Found", Vec::new(), Vec::new(), Duration::ZERO),
                    |r| (r.status, r.headers.clone(), r.body.clone(), r.delay),
                );
                tokio::time::sleep(delay).await;
                let mut head = format!("HTTP/1.1 {status}\r\n");
                for header in headers {
                    head.push_str(&header.replace("@ADDR@", &addr.to_string()));
                    head.push_str("\r\n");
                }
                let _ = write!(
                    head,
                    "Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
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

fn loopback_ok(ip: IpAddr) -> bool {
    ip.is_loopback() || is_public(ip)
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

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn is_public_table() {
    let blocked = [
        "127.0.0.1",
        "127.255.255.254",
        "::1",
        "10.0.0.0",
        "10.255.255.255",
        "172.16.0.0",
        "172.31.255.255",
        "192.168.0.1",
        "192.168.255.255",
        "169.254.0.1",
        "169.254.169.254",
        "fe80::1",
        "febf::1",
        "100.64.0.0",
        "100.127.255.255",
        "fc00::1",
        "fdff::1",
        "224.0.0.1",
        "239.255.255.255",
        "ff02::1",
        "0.0.0.0",
        "::",
        "255.255.255.255",
        "192.0.2.1",
        "198.51.100.1",
        "203.0.113.1",
        "2001:db8::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
    ];
    for text in blocked {
        assert!(!is_public(ip(text)), "{text} must not be public");
    }
    let allowed = [
        "8.8.8.8",
        "1.1.1.1",
        "172.15.255.255",
        "172.32.0.0",
        "100.63.255.255",
        "100.128.0.0",
        "2606:4700::1111",
    ];
    for text in allowed {
        assert!(is_public(ip(text)), "{text} must be public");
    }
}

#[tokio::test]
async fn a_loopback_private_or_metadata_url_is_refused() {
    let client = WebClient::new().unwrap();
    for url in [
        "http://127.0.0.1/",
        "http://10.0.0.1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[::1]/",
        "http://[::ffff:127.0.0.1]/",
    ] {
        let result = client.get(url, 1024).await;
        assert!(
            matches!(result, Err(ToolsError::UrlRefused(_))),
            "{url} must be refused, got {result:?}"
        );
    }
}

#[tokio::test]
async fn userinfo_other_schemes_and_odd_ports_are_refused() {
    let client = WebClient::new().unwrap();
    for url in [
        "https://user:pw@example.com/",
        "ftp://example.com/",
        "file:///etc/passwd",
        "http://example.com:22/",
        "data:text/plain,hi",
        "not a url",
    ] {
        let result = client.get(url, 1024).await;
        assert!(
            matches!(result, Err(ToolsError::UrlRefused(_))),
            "{url} must be refused, got {result:?}"
        );
    }
}

#[tokio::test]
async fn a_redirect_to_a_private_address_is_refused_at_the_redirect() {
    let server = serve(vec![redirect("/hop", "Location: http://10.0.0.1/secret")]).await;
    let client = loopback_client();
    let result = client
        .get(&format!("http://{}/hop", server.addr), 1024)
        .await;
    assert!(
        matches!(result, Err(ToolsError::UrlRefused(_))),
        "got {result:?}"
    );
    server.handle.abort();
}

#[tokio::test]
async fn a_redirect_chain_is_followed_and_final_url_reported() {
    let server = serve(vec![
        redirect("/a", "Location: http://@ADDR@/b"),
        redirect("/b", "Location: http://@ADDR@/c"),
        route("/c", "200 OK", b"<p>arrived</p>"),
    ])
    .await;
    let client = loopback_client();
    let fetched = client
        .get(&format!("http://{}/a", server.addr), 1024)
        .await
        .unwrap();
    assert_eq!(fetched.final_url, format!("http://{}/c", server.addr));
    assert_eq!(fetched.body, b"<p>arrived</p>");
    assert_eq!(fetched.content_type, "text/html");
    server.handle.abort();
}

#[tokio::test]
async fn too_many_redirects_are_refused() {
    let server = serve(vec![redirect("/loop", "Location: http://@ADDR@/loop")]).await;
    let client = loopback_client();
    let result = client
        .get(&format!("http://{}/loop", server.addr), 1024)
        .await;
    assert!(
        matches!(result, Err(ToolsError::UrlRefused(_))),
        "got {result:?}"
    );
    server.handle.abort();
}

#[tokio::test]
async fn content_type_is_lowercased_without_parameters() {
    let mut page = route("/ct", "200 OK", b"hi");
    page.headers = vec!["Content-Type: Text/HTML; charset=UTF-8"];
    let server = serve(vec![page]).await;
    let client = loopback_client();
    let fetched = client
        .get(&format!("http://{}/ct", server.addr), 1024)
        .await
        .unwrap();
    assert_eq!(fetched.content_type, "text/html");
    server.handle.abort();
}

#[tokio::test]
async fn the_connection_goes_to_the_address_that_was_checked() {
    let server = serve(vec![route("/ok", "200 OK", b"pinned body")]).await;
    let client = WebClient::with_hooks(TestHooks {
        address_ok: loopback_ok,
        resolve: Some(|host| {
            if host == "pinned.test" {
                vec![ip("127.0.0.1")]
            } else {
                vec![]
            }
        }),
        timeout: Duration::from_secs(2),
        any_port: true,
    })
    .unwrap();
    let port = server.addr.port();
    let fetched = client
        .get(&format!("http://pinned.test:{port}/ok"), 1024)
        .await
        .unwrap();
    assert_eq!(fetched.body, b"pinned body");

    let mixed = WebClient::with_hooks(TestHooks {
        address_ok: loopback_ok,
        resolve: Some(|_| vec![ip("127.0.0.1"), ip("10.0.0.1")]),
        timeout: Duration::from_secs(2),
        any_port: true,
    })
    .unwrap();
    let result = mixed
        .get(&format!("http://mixed.test:{port}/ok"), 1024)
        .await;
    assert!(
        matches!(result, Err(ToolsError::UrlRefused(_))),
        "got {result:?}"
    );
    server.handle.abort();
}

#[tokio::test]
async fn a_body_over_the_cap_is_too_large_and_a_slow_server_times_out() {
    let mut slow = route("/slow", "200 OK", b"late");
    slow.delay = Duration::from_secs(5);
    let server = serve(vec![route("/big", "200 OK", &[b'x'; 100]), slow]).await;
    let client = loopback_client();
    let result = client.get(&format!("http://{}/big", server.addr), 10).await;
    assert!(
        matches!(result, Err(ToolsError::TooLarge { limit: 10 })),
        "got {result:?}"
    );

    let quick = WebClient::with_hooks(TestHooks {
        address_ok: loopback_ok,
        resolve: None,
        timeout: Duration::from_millis(300),
        any_port: true,
    })
    .unwrap();
    let result = quick
        .get(&format!("http://{}/slow", server.addr), 1024)
        .await;
    assert!(matches!(result, Err(ToolsError::Timeout)), "got {result:?}");
    server.handle.abort();
}

#[tokio::test]
async fn an_error_status_is_http_with_the_code() {
    let server = serve(vec![route("/gone", "404 Not Found", b"nope")]).await;
    let client = loopback_client();
    let result = client
        .get(&format!("http://{}/gone", server.addr), 1024)
        .await;
    assert!(
        matches!(result, Err(ToolsError::Http(404))),
        "got {result:?}"
    );
    server.handle.abort();
}

#[tokio::test]
async fn no_cookies_or_credentials_are_sent() {
    let mut set = route("/set", "200 OK", b"first");
    set.headers = vec![
        "Content-Type: text/plain",
        "Set-Cookie: session=abc123; Path=/",
    ];
    let server = serve(vec![set, route("/ok", "200 OK", b"second")]).await;
    let client = loopback_client();
    client
        .get(&format!("http://{}/set", server.addr), 1024)
        .await
        .unwrap();
    client
        .get(&format!("http://{}/ok", server.addr), 1024)
        .await
        .unwrap();
    let requests = server.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    for request in requests {
        let lower = request.to_lowercase();
        assert!(!lower.contains("cookie:"), "cookie sent: {request}");
        assert!(!lower.contains("authorization:"), "auth sent: {request}");
    }
    server.handle.abort();
}
