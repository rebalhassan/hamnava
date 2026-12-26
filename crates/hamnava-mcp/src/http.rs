//! MCP over HTTP, for apps that serve it online or on this computer.
use crate::{client::render_content, CallResult, McpError, McpTool};
use rmcp::{
    model::{CallToolRequestParams, ClientCapabilities, Implementation, InitializeRequestParams},
    service::{ClientInitializeError, RunningService, ServiceError},
    transport::{
        streamable_http_client::StreamableHttpClientTransportConfig, AuthClient,
        AuthorizationManager, StreamableHttpClientTransport,
    },
    RoleClient, ServiceExt,
};
use serde_json::Value;
use std::time::Duration;

/// Largest reply accepted, matching the local transport.
const MAX_MESSAGE: usize = 1_048_576;
/// How long a local app gets to accept a connection. Windows otherwise retries
/// a refused loopback port for about two seconds.
const LOCAL_CONNECT: Duration = Duration::from_millis(500);
const CLOSE: Duration = Duration::from_secs(2);

/// One connection to an MCP server over HTTP.
pub struct HttpClient {
    service: RunningService<RoleClient, InitializeRequestParams>,
}

impl HttpClient {
    /// Connects to `url`, signed in through `auth` when the server needs it.
    /// Redirects are refused, so a sign-in only ever reaches `url`.
    ///
    /// # Errors
    /// Returns `Unreachable`, `SignInRequired`, `Timeout` or a protocol error.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example() -> Result<(), hamnava_mcp::McpError> {
    /// let client = hamnava_mcp::HttpClient::connect("http://127.0.0.1:27182/mcp", None,
    ///     std::time::Duration::from_secs(4)).await?;
    /// client.shutdown().await;
    /// # Ok(()) }
    /// ```
    pub async fn connect(
        url: &str,
        auth: Option<AuthorizationManager>,
        timeout: Duration,
    ) -> Result<Self, McpError> {
        tokio::time::timeout(timeout, Self::open(url, auth))
            .await
            .map_err(|_| McpError::Timeout("connect"))?
    }

    async fn open(url: &str, auth: Option<AuthorizationManager>) -> Result<Self, McpError> {
        let mut builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
        let local = loopback(url)?;
        if let Some(address) = local {
            builder = builder.no_proxy();
            let attempt = tokio::net::TcpStream::connect(address);
            let answered = tokio::time::timeout(LOCAL_CONNECT, attempt).await;
            if !matches!(answered, Ok(Ok(_))) {
                return Err(McpError::Unreachable);
            }
        }
        let http = builder
            .build()
            .map_err(|_| McpError::Protocol("could not start an HTTP client".into()))?;
        let config = StreamableHttpClientTransportConfig::with_uri(url)
            .max_json_response_size(MAX_MESSAGE)
            .max_sse_event_size(MAX_MESSAGE);
        let client = InitializeRequestParams::new(
            ClientCapabilities::default(),
            Implementation::new("hamnava", env!("CARGO_PKG_VERSION")),
        );
        let service = match auth {
            Some(auth) => {
                let http = AuthClient::new(http, auth);
                client
                    .serve(StreamableHttpClientTransport::with_client(http, config))
                    .await
            }
            None => {
                client
                    .serve(StreamableHttpClientTransport::with_client(http, config))
                    .await
            }
        }
        .map_err(|error| start_error(&error))?;
        Ok(Self { service })
    }

    /// Lists every tool the server offers.
    ///
    /// # Errors
    /// Returns transport, sign-in or timeout errors.
    pub async fn list_tools(&self, timeout: Duration) -> Result<Vec<McpTool>, McpError> {
        let tools = tokio::time::timeout(timeout, self.service.list_all_tools())
            .await
            .map_err(|_| McpError::Timeout("tools/list"))?
            .map_err(|error| call_error(&error))?;
        Ok(tools
            .into_iter()
            .map(|tool| McpTool {
                name: tool.name.into_owned(),
                description: tool.description.unwrap_or_default().into_owned(),
                input_schema: Value::Object((*tool.input_schema).clone()),
                annotations: serde_json::to_value(tool.annotations).unwrap_or_default(),
            })
            .collect())
    }

    /// Calls a tool and renders only its text content.
    ///
    /// # Errors
    /// Returns transport, sign-in or timeout errors; `isError` stays in `CallResult`.
    pub async fn call_tool(
        &self,
        name: &str,
        args: Value,
        timeout: Duration,
    ) -> Result<CallResult, McpError> {
        let mut params = CallToolRequestParams::new(name.to_owned());
        if let Value::Object(args) = args {
            params = params.with_arguments(args);
        }
        let result = tokio::time::timeout(timeout, self.service.call_tool(params))
            .await
            .map_err(|_| McpError::Timeout("tools/call"))?
            .map_err(|error| call_error(&error))?;
        let content = result
            .content
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| McpError::Protocol("invalid content".into()))?;
        Ok(CallResult {
            text: render_content(&content),
            is_error: result.is_error.unwrap_or(false),
        })
    }

    /// Ends the session, waiting at most two seconds.
    pub async fn shutdown(mut self) {
        let _ = self.service.close_with_timeout(CLOSE).await;
    }
}

/// The address to try first when `url` is an app on this computer.
fn loopback(url: &str) -> Result<Option<(std::net::IpAddr, u16)>, McpError> {
    let invalid = || McpError::Protocol("invalid server address".into());
    let url = url::Url::parse(url).map_err(|_| invalid())?;
    let ip = match url.host().ok_or_else(invalid)? {
        url::Host::Ipv4(ip) => std::net::IpAddr::V4(ip),
        url::Host::Ipv6(ip) => std::net::IpAddr::V6(ip),
        url::Host::Domain(_) => return Ok(None),
    };
    let port = url.port_or_known_default().ok_or_else(invalid)?;
    Ok(ip.is_loopback().then_some((ip, port)))
}

/// Server text is never kept: it can quote private content.
fn start_error(error: &ClientInitializeError) -> McpError {
    if error.is_authorization_required() || error.auth_challenge().is_some() {
        return McpError::SignInRequired;
    }
    match error {
        ClientInitializeError::TransportError { .. }
        | ClientInitializeError::ConnectionClosed(_) => McpError::Unreachable,
        ClientInitializeError::JsonRpcError(_) => {
            McpError::Server("request rejected by server".into())
        }
        _ => McpError::Protocol("unexpected reply while connecting".into()),
    }
}

fn call_error(error: &ServiceError) -> McpError {
    if error.is_authorization_required() || error.auth_challenge().is_some() {
        return McpError::SignInRequired;
    }
    match error {
        ServiceError::McpError(_) => McpError::Server("request rejected by server".into()),
        ServiceError::TransportSend(_) => McpError::Unreachable,
        ServiceError::TransportClosed => McpError::Closed,
        _ => McpError::Protocol("unexpected reply".into()),
    }
}
