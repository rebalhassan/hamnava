//! Typed failures for both transports.
/// An MCP transport or server failure.
#[derive(Debug, Clone, thiserror::Error)]
pub enum McpError {
    /// Failed to spawn the configured process.
    #[error("could not start MCP server: {0}")]
    Spawn(String),
    /// The operation exceeded its deadline.
    #[error("MCP {0} timed out")]
    Timeout(&'static str),
    /// Invalid framing or JSON-RPC data.
    #[error("MCP protocol error: {0}")]
    Protocol(String),
    /// A JSON-RPC error response.
    #[error("MCP server error: {0}")]
    Server(String),
    /// The server exited during startup; holds the end of its stderr with env values redacted.
    #[error("MCP server exited during startup")]
    Exited(String),
    /// The transport is closed.
    #[error("MCP server closed")]
    Closed,
    /// Nothing answered at the server's address.
    #[error("MCP server is not reachable")]
    Unreachable,
    /// The server needs the user to sign in, or to sign in again.
    #[error("MCP server requires sign-in")]
    SignInRequired,
}
