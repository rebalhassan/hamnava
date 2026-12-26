//! A local web server and fixed search results for tests that fetch pages.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use hamnava_tools::net::WebClient;
use hamnava_tools::search::{SearchHit, SearchProvider};
use hamnava_tools::ToolsError;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::toolbox::ToolDeps;

/// A running local server and the paths it was asked for.
pub(crate) struct LocalSite {
    /// Where it listens.
    pub addr: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl LocalSite {
    /// An address on this server.
    pub(crate) fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    /// Every path requested so far, in order.
    pub(crate) fn requested(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for LocalSite {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Serves `(path, content type, body)` triples; any other path is a 404.
pub(crate) async fn serve(routes: Vec<(&'static str, &'static str, String)>) -> LocalSite {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let routes = Arc::new(routes);
    let log = Arc::clone(&seen);
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let routes = Arc::clone(&routes);
            let log = Arc::clone(&log);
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
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                log.lock().unwrap().push(path.clone());
                let (status, kind, body) = routes.iter().find(|(p, _, _)| *p == path).map_or(
                    ("404 Not Found", "text/plain", String::new()),
                    |(_, k, b)| ("200 OK", *k, b.clone()),
                );
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(body.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    LocalSite { addr, seen, task }
}

/// A search that always answers with the same hits.
pub(crate) struct FixedSearch(pub Vec<SearchHit>);

#[async_trait::async_trait]
impl SearchProvider for FixedSearch {
    async fn search(&self, _query: &str) -> Result<Vec<SearchHit>, ToolsError> {
        Ok(self.0.clone())
    }
}

/// A search hit for `url`.
pub(crate) fn hit(url: &str) -> SearchHit {
    SearchHit {
        title: "Result".into(),
        url: url.into(),
        snippet: "A result.".into(),
    }
}

/// Deps whose web client may reach loopback and whose search answers `hits`.
pub(crate) fn local_deps(hits: Vec<SearchHit>) -> ToolDeps {
    let mut deps = ToolDeps::new(Arc::new(hamnava_secrets::NullSecretStore::new()));
    deps.web = Some(WebClient::for_local_tests().unwrap());
    deps.search_override = Some(Arc::new(FixedSearch(hits)));
    deps
}
