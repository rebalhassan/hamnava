//! Shared value types referenced by `CoreCommand` and `CoreEvent`.
use std::time::Duration;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Identifies which configured LLM provider is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    /// A locally running Ollama server.
    Ollama,
    /// The Anthropic API.
    Anthropic,
    /// Any OpenAI-compatible HTTP API.
    OpenAiCompat,
    /// A user-configured HTTP/JSON API endpoint.
    CustomApi,
    /// Hamnava's starter credits, chosen by the Settings toggle rather than the provider list.
    Credits,
}

/// Uniquely identifies a single agent action awaiting or under confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ActionId(Uuid);

impl ActionId {
    /// Generates a new, process-unique action id.
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for ActionId {
    fn default() -> Self {
        Self::new()
    }
}

/// Uniquely identifies one assistant message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MessageId(Uuid);

impl MessageId {
    /// Generates a new, process-unique message id.
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for MessageId {
    fn default() -> Self {
        Self::new()
    }
}

/// Ties a `Failed` event to the matching `tracing::error!` record so a user
/// can point support at a specific failure by its short displayed token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CorrelationId(Uuid);

impl CorrelationId {
    /// Generates a new, process-unique correlation id.
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for CorrelationId {
    fn default() -> Self {
        Self::new()
    }
}

/// Token accounting for one completed response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Tokens consumed by the prompt.
    pub input_tokens: u32,
    /// Tokens consumed by the response.
    pub output_tokens: u32,
}

/// How risky a pending confirm-class agent action is judged to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    /// Reversible, low-impact action.
    Low,
    /// Moderately impactful action.
    Medium,
    /// Irreversible or high-impact action.
    High,
}

/// The result of one agent loop step, reported via `CoreEvent::AgentStep`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepOutcome {
    /// The step completed successfully.
    Success,
    /// The step failed.
    Failure {
        /// A human-readable explanation of the failure.
        reason: String,
    },
    /// The step is a confirm-class action awaiting a user decision.
    AwaitingConfirm,
}

/// The user's answer to a `CoreEvent::ConfirmRequested` prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmDecision {
    /// The user approved the action.
    Approve,
    /// The user denied the action.
    Deny,
}

/// What caused the panel to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerSource {
    /// The global hotkey was pressed.
    Hotkey,
    /// A secondary process instance requested it over IPC.
    Ipc,
}

/// The curated classification of a provider/session failure, per
/// `DESIGN_Core.md` §10's retry table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// Provider credentials are missing or rejected.
    Auth,
    /// The provider is rate-limiting requests.
    RateLimit {
        /// How long to wait before retrying, per the provider's response.
        retry_after: Duration,
    },
    /// A network-level failure occurred.
    Network,
    /// The request timed out.
    Timeout,
    /// The prompt exceeded the provider's context window.
    ContextTooLong,
    /// The provider returned a response the client couldn't parse.
    BadResponse,
    /// The provider refused to answer the request.
    Refused,
    /// `attach_screen` was set but the platform backend has no screen
    /// capturer (M4).
    ScreenCaptureUnavailable,
    /// `attach_screen` was set and a capturer exists, but the capture
    /// itself failed (M4) -- the prompt still completes without an image.
    ScreenCaptureFailed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_stable_across_clone() {
        let a = ActionId::new();
        let b = ActionId::new();
        assert_ne!(a, b);
        assert_eq!(a, a.clone());
    }

    #[test]
    fn error_kind_rate_limit_carries_retry_after() {
        let kind = ErrorKind::RateLimit {
            retry_after: std::time::Duration::from_secs(5),
        };
        match kind {
            ErrorKind::RateLimit { retry_after } => {
                assert_eq!(retry_after, std::time::Duration::from_secs(5));
            }
            other => panic!("expected RateLimit, got {other:?}"),
        }
    }
}
