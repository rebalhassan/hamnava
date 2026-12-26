//! Bounded newline JSON-RPC with owned process and reader lifetimes.
use crate::McpError;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{oneshot, Mutex as AsyncMutex},
    task::JoinHandle,
};

const MAX_MESSAGE: usize = 1_048_576;
/// Bytes of stderr kept to explain a server that dies during startup.
const STDERR_TAIL: usize = 2048;
const PROTOCOL_VERSION: &str = "2025-06-18";
const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = [PROTOCOL_VERSION, "2025-03-26", "2024-11-05"];
type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, McpError>>>>>;

/// A local MCP server launch specification. Environment values are secrets.
pub struct ServerSpec {
    /// Validated server identifier.
    pub name: String,
    /// Executable, never a shell command string.
    pub command: String,
    /// Executable arguments.
    pub args: Vec<String>,
    /// Environment overrides loaded from the keychain.
    pub env: Vec<(String, String)>,
}
/// A discovered MCP tool.
#[derive(Debug, Clone, Deserialize)]
pub struct McpTool {
    /// Original server tool name.
    pub name: String,
    /// Human-readable server description.
    #[serde(default)]
    pub description: String,
    /// Server-provided JSON Schema.
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
    /// The server's own hints about the tool. Untrusted; `null` when absent.
    #[serde(default)]
    pub annotations: Value,
}
/// Text content and server-reported execution status.
#[derive(Debug, Clone)]
pub struct CallResult {
    /// Joined text content; non-text content is described as omitted.
    pub text: String,
    /// Whether the server reported a tool error.
    pub is_error: bool,
}
/// Owns one MCP server process, its pipes and all background tasks.
pub struct McpClient {
    child: Child,
    stdin: AsyncMutex<Option<ChildStdin>>,
    pending: Pending,
    closed: Arc<Mutex<Option<McpError>>>,
    next_id: AtomicU64,
    reader: Option<JoinHandle<()>>,
    stderr: Option<JoinHandle<()>>,
}

struct RequestGuard {
    pending: Pending,
    id: u64,
}
impl Drop for RequestGuard {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.remove(&self.id);
        }
    }
}

/// Joins text content; anything else is described as omitted.
pub fn render_content(content: &[Value]) -> String {
    let field = |item: &Value, name| item.get(name).and_then(Value::as_str).map(str::to_owned);
    content
        .iter()
        .map(|item| match field(item, "type").as_deref() {
            Some("text") => field(item, "text").unwrap_or_default(),
            kind => format!("[{} omitted]", kind.unwrap_or("unknown")),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn close(pending: &Pending, closed: &Mutex<Option<McpError>>, error: &McpError) {
    if let Ok(mut state) = closed.lock() {
        *state = Some(error.clone());
    }
    if let Ok(mut pending) = pending.lock() {
        for (_, sender) in pending.drain() {
            let _ = sender.send(Err(error.clone()));
        }
    }
}

async fn read_line(
    reader: &mut (impl tokio::io::AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
) -> Result<bool, McpError> {
    line.clear();
    loop {
        let buffer = reader.fill_buf().await.map_err(|_| McpError::Closed)?;
        if buffer.is_empty() {
            return if line.is_empty() {
                Ok(false)
            } else {
                Err(McpError::Protocol("unterminated message".into()))
            };
        }
        let length = buffer
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(buffer.len(), |index| index.saturating_add(1));
        if line.len().saturating_add(length) > MAX_MESSAGE {
            return Err(McpError::Protocol("message too large".into()));
        }
        let ended = buffer.get(length.saturating_sub(1)) == Some(&b'\n');
        line.extend_from_slice(buffer.get(..length).ok_or(McpError::Closed)?);
        reader.consume(length);
        if ended {
            return Ok(true);
        }
    }
}

/// Starts the server process with piped stdio.
fn spawn(program: &str, spec: &ServerSpec) -> std::io::Result<Child> {
    let mut command = Command::new(program);
    // Launched via `npm run`, Hamnava inherits npm_* vars; npx then runs the
    // server as a script of Hamnava's own package and can't find it on Windows.
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_")
        {
            command.env_remove(key);
        }
    }
    // Never start in Hamnava's own folder: npx treats the nearest package.json
    // (`hamnava`) as the project and then can't find the server's bin on Windows.
    command
        .current_dir(std::env::temp_dir())
        .args(&spec.args)
        .envs(spec.env.iter().cloned())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command.spawn()
}

/// Drains stderr, keeping only its last [`STDERR_TAIL`] bytes.
async fn keep_tail(mut stderr: tokio::process::ChildStderr, tail: Arc<Mutex<Vec<u8>>>) {
    let mut chunk = [0_u8; 1024];
    while let Ok(read @ 1..) = tokio::io::AsyncReadExt::read(&mut stderr, &mut chunk).await {
        if let (Ok(mut tail), Some(bytes)) = (tail.lock(), chunk.get(..read)) {
            tail.extend_from_slice(bytes);
            let excess = tail.len().saturating_sub(STDERR_TAIL);
            tail.drain(..excess);
        }
    }
    tracing::debug!("MCP stderr stream closed");
}

/// Waits briefly for a dying server's stderr, then returns its tail with env values redacted.
async fn exited(
    task: Option<JoinHandle<()>>,
    tail: &Mutex<Vec<u8>>,
    env: &[(String, String)],
) -> McpError {
    if let Some(task) = task {
        let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
    }
    let bytes = tail.lock().map(|tail| tail.clone()).unwrap_or_default();
    let mut output = String::from_utf8_lossy(&bytes).trim().to_string();
    for (_, value) in env.iter().filter(|(_, value)| value.len() >= 4) {
        output = output.replace(value.as_str(), "[redacted]");
    }
    McpError::Exited(output)
}

impl McpClient {
    /// Spawns a server, initializes MCP and notifies it that the client is ready.
    ///
    /// # Errors
    /// Returns spawn, timeout or protocol errors. Failed startup kills the child.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(spec: hamnava_mcp::ServerSpec) -> Result<(), hamnava_mcp::McpError> {
    /// let client = hamnava_mcp::McpClient::start(&spec, std::time::Duration::from_secs(10)).await?;
    /// client.shutdown().await;
    /// # Ok(()) }
    /// ```
    pub async fn start(spec: &ServerSpec, timeout: Duration) -> Result<Self, McpError> {
        let mut child = match spawn(&spec.command, spec) {
            // Windows PATH lookup only appends `.exe`; npx, npm and friends ship as `.cmd`.
            #[cfg(windows)]
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && std::path::Path::new(&spec.command).extension().is_none() =>
            {
                spawn(&format!("{}.cmd", spec.command), spec)
            }
            result => result,
        }
        .map_err(|error| McpError::Spawn(error.to_string()))?;
        let stdin = child.stdin.take().ok_or(McpError::Closed)?;
        let stdout = child.stdout.take().ok_or(McpError::Closed)?;
        let stderr = child.stderr.take().ok_or(McpError::Closed)?;
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let closed = Arc::new(Mutex::new(None));
        let reader_pending = Arc::clone(&pending);
        let reader_closed = Arc::clone(&closed);
        let reader = tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut line = Vec::new();
            let error = loop {
                match read_line(&mut reader, &mut line).await {
                    Ok(false) => break McpError::Closed,
                    Err(error) => break error,
                    Ok(true) => {}
                }
                // Launchers and servers sometimes print banners or warnings to
                // stdout; skip them instead of dropping the whole connection.
                let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                    continue;
                };
                if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
                    break McpError::Protocol("invalid JSON-RPC version".into());
                }
                if let Some(id) = message.get("id").and_then(Value::as_u64) {
                    // Server-initiated requests are unsupported; ignore them rather
                    // than interpreting them as tool responses. Capabilities are empty.
                    if message.get("method").is_some() {
                        continue;
                    }
                    let sender = reader_pending
                        .lock()
                        .ok()
                        .and_then(|mut pending| pending.remove(&id));
                    if let Some(sender) = sender {
                        let result = if message.get("error").is_some() {
                            Err(McpError::Server("request rejected by server".into()))
                        } else {
                            message
                                .get("result")
                                .cloned()
                                .ok_or_else(|| McpError::Protocol("missing result".into()))
                        };
                        let _ = sender.send(result);
                    }
                }
            };
            close(&reader_pending, &reader_closed, &error);
        });
        // Never log server stderr: it can contain env secrets or tool data. Only
        // the tail is kept, and only returned (redacted) if startup fails.
        let tail = Arc::new(Mutex::new(Vec::new()));
        let stderr = tokio::spawn(keep_tail(stderr, Arc::clone(&tail)));
        let mut client = Self {
            child,
            stdin: AsyncMutex::new(Some(stdin)),
            pending,
            closed,
            next_id: AtomicU64::new(1),
            reader: Some(reader),
            stderr: Some(stderr),
        };
        let response = match client.request("initialize",json!({"protocolVersion":PROTOCOL_VERSION,"capabilities":{},"clientInfo":{"name":"hamnava","version":env!("CARGO_PKG_VERSION")}}),timeout).await {
            Err(McpError::Closed) => {
                let task = client.stderr.take();
                return Err(exited(task, &tail, &spec.env).await);
            }
            result => result?,
        };
        // The server may answer with any version it supports; accept every
        // revision whose tools/list + tools/call shape this client speaks.
        let negotiated = response.get("protocolVersion").and_then(Value::as_str);
        if !negotiated.is_some_and(|version| SUPPORTED_PROTOCOL_VERSIONS.contains(&version)) {
            return Err(McpError::Protocol("unsupported protocol version".into()));
        }
        tokio::time::timeout(
            timeout,
            client.write(json!({"jsonrpc":"2.0","method":"notifications/initialized"})),
        )
        .await
        .map_err(|_| McpError::Timeout("initialize"))??;
        Ok(client)
    }

    async fn write(&self, value: Value) -> Result<(), McpError> {
        let mut bytes =
            serde_json::to_vec(&value).map_err(|_| McpError::Protocol("invalid request".into()))?;
        if bytes.len() >= MAX_MESSAGE {
            return Err(McpError::Protocol("message too large".into()));
        }
        bytes.push(b'\n');
        let mut guard = self.stdin.lock().await;
        let stdin = guard.as_mut().ok_or(McpError::Closed)?;
        stdin
            .write_all(&bytes)
            .await
            .map_err(|_| McpError::Closed)?;
        stdin.flush().await.map_err(|_| McpError::Closed)?;
        drop(guard);
        Ok(())
    }

    // Hold the closed-state lock until registration to prevent an EOF/register race.
    #[allow(clippy::significant_drop_tightening)]
    async fn request(
        &self,
        method: &'static str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, McpError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        {
            let closed = self.closed.lock().map_err(|_| McpError::Closed)?;
            if let Some(error) = closed.as_ref() {
                return Err(error.clone());
            }
            self.pending
                .lock()
                .map_err(|_| McpError::Closed)?
                .insert(id, sender);
        }
        let _guard = RequestGuard {
            pending: Arc::clone(&self.pending),
            id,
        };
        tokio::time::timeout(timeout, async {
            self.write(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
                .await?;
            receiver.await.map_err(|_| McpError::Closed)?
        })
        .await
        .map_err(|_| McpError::Timeout(method))?
    }

    /// Lists tools, following at most ten pagination cursors.
    ///
    /// # Errors
    /// Returns protocol, timeout or server errors.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: hamnava_mcp::McpClient) -> Result<(), hamnava_mcp::McpError> {
    /// let tools = client.list_tools(std::time::Duration::from_secs(10)).await?;
    /// assert!(tools.iter().all(|tool| !tool.name.is_empty()));
    /// client.shutdown().await;
    /// # Ok(()) }
    /// ```
    pub async fn list_tools(&self, timeout: Duration) -> Result<Vec<McpTool>, McpError> {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut tools = Vec::new();
        let mut params = json!({});
        for _ in 0..10 {
            let response = self
                .request(
                    "tools/list",
                    params,
                    deadline.saturating_duration_since(tokio::time::Instant::now()),
                )
                .await?;
            let page: Vec<McpTool> = serde_json::from_value(
                response
                    .get("tools")
                    .cloned()
                    .ok_or_else(|| McpError::Protocol("missing tools".into()))?,
            )
            .map_err(|_| McpError::Protocol("invalid tools".into()))?;
            tools.extend(page);
            let Some(cursor) = response.get("nextCursor").and_then(Value::as_str) else {
                return Ok(tools);
            };
            params = json!({"cursor":cursor});
        }
        Err(McpError::Protocol("too many tool pages".into()))
    }

    /// Calls a discovered tool and renders only text content.
    ///
    /// # Errors
    /// Returns transport or malformed result errors; `isError` stays in `CallResult`.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: hamnava_mcp::McpClient) -> Result<(), hamnava_mcp::McpError> {
    /// let result = client.call_tool("echo", serde_json::json!({"message":"hi"}),
    ///     std::time::Duration::from_secs(30)).await?;
    /// assert!(!result.is_error);
    /// client.shutdown().await;
    /// # Ok(()) }
    /// ```
    pub async fn call_tool(
        &self,
        name: &str,
        args: Value,
        timeout: Duration,
    ) -> Result<CallResult, McpError> {
        let response = self
            .request("tools/call", json!({"name":name,"arguments":args}), timeout)
            .await?;
        let content = response
            .get("content")
            .and_then(Value::as_array)
            .ok_or_else(|| McpError::Protocol("missing content".into()))?;
        Ok(CallResult {
            text: render_content(content),
            is_error: response
                .get("isError")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    /// Returns the owned process identifier for lifecycle diagnostics.
    ///
    /// # Examples
    /// ```no_run
    /// # fn example(client: &hamnava_mcp::McpClient) {
    /// let _pid = client.process_id();
    /// # }
    /// ```
    #[must_use]
    pub fn process_id(&self) -> Option<u32> {
        self.child.id()
    }

    /// Closes stdin, waits up to two seconds, then kills and reaps the child.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: hamnava_mcp::McpClient) {
    /// client.shutdown().await;
    /// # }
    /// ```
    pub async fn shutdown(mut self) {
        self.stdin.get_mut().take();
        if tokio::time::timeout(Duration::from_secs(2), self.child.wait())
            .await
            .is_err()
        {
            let _ = self.child.kill().await;
            let _ = self.child.wait().await;
        }
        for task in [self.reader.take(), self.stderr.take()]
            .into_iter()
            .flatten()
        {
            task.abort();
            let _ = task.await;
        }
    }
}
impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        if let Some(task) = self.reader.take() {
            task.abort();
        }
        if let Some(task) = self.stderr.take() {
            task.abort();
        }
        close(&self.pending, &self.closed, &McpError::Closed);
    }
}
