//! A tiny loopback HTTP server for tests. Compiled only with `test-server`.
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fmt::Write as _,
    sync::{Arc, Mutex, PoisonError},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

/// One request the fixture received.
#[derive(Debug, Clone)]
pub struct Request {
    /// HTTP method.
    pub method: String,
    /// Path with its query.
    pub path: String,
    /// Headers with lowercase names.
    pub headers: HashMap<String, String>,
    /// Body text.
    pub body: String,
}

/// What the fixture answers.
#[derive(Debug, Clone)]
pub struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
    hang: bool,
}
impl Reply {
    /// A bodyless reply.
    #[must_use]
    pub const fn status(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: String::new(),
            hang: false,
        }
    }
    /// A JSON reply.
    #[must_use]
    pub fn json(status: u16, body: &Value) -> Self {
        let mut reply = Self::status(status).header("content-type", "application/json");
        reply.body = body.to_string();
        reply
    }
    /// A single server-sent event carrying JSON.
    #[must_use]
    pub fn event(body: &Value) -> Self {
        let mut reply = Self::status(200).header("content-type", "text/event-stream");
        reply.body = format!("event: message\ndata: {body}\n\n");
        reply
    }
    /// Accepts the request and never answers.
    #[must_use]
    pub const fn hang() -> Self {
        let mut reply = Self::status(200);
        reply.hang = true;
        reply
    }
    /// Adds a header.
    #[must_use]
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

/// A running fixture; dropping it stops the server.
pub struct HttpFixture {
    /// `http://127.0.0.1:<port>`.
    pub origin: String,
    requests: Arc<Mutex<Vec<Request>>>,
    task: tokio::task::JoinHandle<()>,
}
impl HttpFixture {
    /// Starts a server answering every request with `handler(origin, request)`.
    ///
    /// # Errors
    /// Returns an error when no loopback port can be bound.
    pub async fn start(
        handler: impl Fn(&str, &Request) -> Reply + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let origin = format!("http://{}", listener.local_addr()?);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (seen, base, handler) = (Arc::clone(&requests), origin.clone(), Arc::new(handler));
        let task = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                let (seen, base, handler) = (Arc::clone(&seen), base.clone(), Arc::clone(&handler));
                connections.spawn(async move {
                    let _ = serve(stream, &seen, |request| handler(&base, request)).await;
                });
            }
        });
        Ok(Self {
            origin,
            requests,
            task,
        })
    }
    /// Every request received so far.
    #[must_use]
    pub fn requests(&self) -> Vec<Request> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}
impl Drop for HttpFixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(
    mut stream: TcpStream,
    seen: &Mutex<Vec<Request>>,
    handler: impl Fn(&Request) -> Reply + Send,
) -> std::io::Result<()> {
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 4096];
    let request = loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Ok(());
        }
        bytes.extend_from_slice(chunk.get(..read).unwrap_or_default());
        if let Some(request) = parse(&String::from_utf8_lossy(&bytes)) {
            break request;
        }
    };
    seen.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(request.clone());
    let reply = handler(&request);
    if reply.hang {
        std::future::pending::<()>().await;
    }
    let mut head = format!(
        "HTTP/1.1 {} Fixture\r\ncontent-length: {}\r\nconnection: close\r\n",
        reply.status,
        reply.body.len()
    );
    for (name, value) in &reply.headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    stream
        .write_all(format!("{head}\r\n{}", reply.body).as_bytes())
        .await?;
    stream.shutdown().await
}

/// Parses a request once its whole body has arrived.
fn parse(text: &str) -> Option<Request> {
    let (head, body) = text.split_once("\r\n\r\n")?;
    let mut lines = head.lines();
    let mut first = lines.next()?.split(' ');
    let (method, path) = (first.next()?.to_owned(), first.next()?.to_owned());
    let headers: HashMap<_, _> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let length = headers
        .get("content-length")
        .and_then(|length| length.parse().ok())
        .unwrap_or(0);
    (body.len() >= length).then(|| Request {
        method,
        path,
        headers,
        body: body.to_owned(),
    })
}

/// Answers as an online app that needs a browser sign-in and offers `tools`.
/// Access tokens last `expires_in` seconds; renewing works if `renews`.
#[must_use]
pub fn online_reply(
    origin: &str,
    request: &Request,
    tools: &[&str],
    expires_in: u32,
    renews: bool,
) -> Reply {
    let token = |access: &str, refresh: &str, expires_in: u32| {
        Reply::json(
            200,
            &json!({"access_token": access, "token_type": "Bearer",
                "expires_in": expires_in, "refresh_token": refresh}),
        )
    };
    match request.path.as_str() {
        "/.well-known/oauth-protected-resource/mcp" => Reply::json(
            200,
            &json!({"resource": format!("{origin}/mcp"), "authorization_servers": [origin]}),
        ),
        "/.well-known/oauth-authorization-server" => Reply::json(
            200,
            &json!({
                "issuer": origin,
                "authorization_endpoint": format!("{origin}/authorize"),
                "token_endpoint": format!("{origin}/token"),
                "registration_endpoint": format!("{origin}/register"),
                "response_types_supported": ["code"],
                "code_challenge_methods_supported": ["S256"],
                "token_endpoint_auth_methods_supported": ["none"],
            }),
        ),
        "/register" => {
            let mut body: Value = serde_json::from_str(&request.body).unwrap_or_default();
            if let Some(body) = body.as_object_mut() {
                body.insert("client_id".into(), json!("client-1"));
            }
            Reply::json(201, &body)
        }
        "/token" if !request.body.contains("grant_type=refresh_token") => {
            token("access-1", "refresh-1", expires_in)
        }
        "/token" if renews => token("access-2", "refresh-2", 3600),
        "/token" => Reply::json(400, &json!({"error": "invalid_grant"})),
        "/mcp" if request.headers.contains_key("authorization") => mcp_reply(request, tools, false),
        "/mcp" => Reply::status(401).header(
            "www-authenticate",
            &format!(
                "Bearer resource_metadata=\"{origin}/.well-known/oauth-protected-resource/mcp\""
            ),
        ),
        _ => Reply::status(404),
    }
}

/// Acts as a browser whose user answers the sign-in page at `page` with
/// `answer`, such as `code=1` or `error=access_denied`.
///
/// # Errors
/// Returns an error when the page's return address does not answer.
pub async fn answer_sign_in(page: &str, answer: &str) -> std::io::Result<()> {
    let invalid = || std::io::Error::from(std::io::ErrorKind::InvalidInput);
    let page = url::Url::parse(page).map_err(|_| invalid())?;
    let query: HashMap<_, _> = page.query_pairs().into_owned().collect();
    let (Some(back), Some(state)) = (query.get("redirect_uri"), query.get("state")) else {
        return Err(invalid());
    };
    let back = url::Url::parse(back).map_err(|_| invalid())?;
    let port = back.port().ok_or_else(invalid)?;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    let request = format!(
        "GET {}?{answer}&state={state} HTTP/1.1\r\nhost: 127.0.0.1\r\n\r\n",
        back.path()
    );
    stream.write_all(request.as_bytes()).await?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.map(drop)
}

/// Answers as an MCP server offering `tools`; every call echoes its `text` argument.
#[must_use]
pub fn mcp_reply(request: &Request, tools: &[&str], stream: bool) -> Reply {
    if request.method != "POST" {
        return Reply::status(405);
    }
    let message: Value = serde_json::from_str(&request.body).unwrap_or_default();
    let Some(id) = message.get("id") else {
        return Reply::status(202);
    };
    let result = match message.get("method").and_then(Value::as_str) {
        Some("initialize") => json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "fixture", "version": "1"},
        }),
        Some("tools/list") => json!({"tools": tools.iter().map(|name| json!({
            "name": name, "description": name, "inputSchema": {"type": "object"},
        })).collect::<Vec<_>>()}),
        Some("tools/call") => {
            let text = message
                .pointer("/params/arguments/text")
                .cloned()
                .unwrap_or_else(|| json!(""));
            json!({"content": [{"type": "text", "text": text}], "isError": false})
        }
        _ => {
            return Reply::json(
                200,
                &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"unknown"}}),
            )
        }
    };
    let body = json!({"jsonrpc": "2.0", "id": id, "result": result});
    if stream {
        Reply::event(&body)
    } else {
        Reply::json(200, &body)
    }
}
