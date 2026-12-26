//! One type over both ways of reaching a server.
use crate::{CallResult, HttpClient, McpClient, McpError, McpTool};
use serde_json::Value;
use std::time::Duration;

/// A running connection, whichever transport it uses.
pub enum Connection {
    /// A program Hamnava started.
    Stdio(Box<McpClient>),
    /// A server reached over HTTP.
    Http(Box<HttpClient>),
}
impl From<McpClient> for Connection {
    fn from(client: McpClient) -> Self {
        Self::Stdio(Box::new(client))
    }
}
impl From<HttpClient> for Connection {
    fn from(client: HttpClient) -> Self {
        Self::Http(Box::new(client))
    }
}
impl Connection {
    /// Lists the server's tools.
    ///
    /// # Errors
    /// Returns the transport's error.
    pub async fn list_tools(&self, timeout: Duration) -> Result<Vec<McpTool>, McpError> {
        match self {
            Self::Stdio(client) => client.list_tools(timeout).await,
            Self::Http(client) => client.list_tools(timeout).await,
        }
    }
    /// Calls one tool.
    ///
    /// # Errors
    /// Returns the transport's error; a tool's own failure stays in `CallResult`.
    pub async fn call_tool(
        &self,
        name: &str,
        args: Value,
        timeout: Duration,
    ) -> Result<CallResult, McpError> {
        match self {
            Self::Stdio(client) => client.call_tool(name, args, timeout).await,
            Self::Http(client) => client.call_tool(name, args, timeout).await,
        }
    }
    /// Closes the connection.
    pub async fn shutdown(self) {
        match self {
            Self::Stdio(client) => client.shutdown().await,
            Self::Http(client) => client.shutdown().await,
        }
    }
}
