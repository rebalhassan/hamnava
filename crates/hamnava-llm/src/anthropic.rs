//! Anthropic backend. See `DESIGN_Core.md` §8.4.

mod body;
mod held;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use eventsource_stream::Eventsource;
use futures_core::stream::BoxStream;
use futures_util::StreamExt;
use serde::Deserialize;

use hamnava_account::{AccountClient, AccountError};
use hamnava_net::{AllowedHost, NetClient, NetPolicy};
use hamnava_secrets::{Secret, SecretKey, SecretStore};

use crate::error::ProviderError;
use crate::provider::{PreparedChat, Provider};
use crate::types::{
    Capabilities, ChatEvent, ChatPrefix, ChatRequest, ProviderId, StopReason, Usage,
};

const MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_VERSION: &str = "2023-06-01";
/// Claude's context window at the time of writing. Not probed at
/// runtime — Anthropic has no capabilities endpoint this crate calls.
const MAX_CONTEXT: u32 = 200_000;

/// Where requests go: Anthropic with the user's key, or Hamnava's proxy with the account token.
#[derive(Clone)]
enum Route {
    Direct { url: String },
    Credits(Arc<AccountClient>),
}

/// The Anthropic API. Always `data_leaves_device() == true`.
#[derive(Clone)]
pub struct AnthropicProvider {
    model: String,
    /// Already-lowercased `output_config.effort` value (`"low"` ..
    /// `"max"`) — `hamnava-llm` cannot depend on `hamnava_core::Effort`
    /// (§4.1), so the caller (`ProviderRegistry`, Task 10, built from
    /// `hamnava-core`) converts the config enum to this plain string. Empty
    /// disables thinking for bounded auxiliary calls such as visual location.
    effort: String,
    net: Arc<NetClient>,
    policy: Arc<NetPolicy>,
    secrets: Arc<dyn SecretStore>,
    route: Route,
}

impl AnthropicProvider {
    /// Builds a provider for the given `model` and `effort`, using
    /// `secrets` to look up the API key at request time.
    #[must_use]
    pub fn new(
        model: String,
        effort: String,
        net: Arc<NetClient>,
        policy: Arc<NetPolicy>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            model,
            effort,
            net,
            policy,
            secrets,
            route: Route::Direct {
                url: MESSAGES_URL.to_owned(),
            },
        }
    }

    /// The starter-credits provider: same wire format, sent to Hamnava's
    /// proxy, which chooses the model and strips thinking/effort settings.
    #[must_use]
    ///
    /// # Examples
    /// ```
    /// let _constructor = hamnava_llm::AnthropicProvider::credits;
    /// ```
    pub fn credits(
        account: Arc<AccountClient>,
        net: Arc<NetClient>,
        policy: Arc<NetPolicy>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            model: String::new(),
            effort: "low".to_owned(),
            net,
            policy,
            secrets,
            route: Route::Credits(account),
        }
    }

    fn host(&self) -> Result<AllowedHost, ProviderError> {
        Ok(match &self.route {
            Route::Direct { url } => AllowedHost::parse(url, &self.policy),
            Route::Credits(account) => AllowedHost::parse(&account.proxy_url(), &self.policy),
        }?)
    }

    /// The auth header for this route, looked up afresh for each request.
    async fn credential(&self) -> Result<(&'static str, Secret), ProviderError> {
        match &self.route {
            Route::Direct { .. } => {
                // Keychain access is synchronous and, on Linux, drives zbus's own
                // blocking layer — calling it on a Tokio worker panics ("Cannot
                // start a runtime from within a runtime"), so hop to the blocking pool.
                let secrets = Arc::clone(&self.secrets);
                let key = tokio::task::spawn_blocking(move || {
                    secrets.require(SecretKey::AnthropicApiKey)
                })
                .await
                .map_err(|err| ProviderError::SecretUnavailable(err.to_string()))??;
                Ok(("x-api-key", key))
            }
            Route::Credits(account) => {
                let token = account.access_token().await.map_err(credits_error)?;
                let bearer = Secret::new(format!("Bearer {}", token.expose()));
                Ok(("authorization", bearer))
            }
        }
    }
}

#[derive(Deserialize)]
struct MessageStartEvent {
    message: MessageStartInner,
}
#[derive(Deserialize)]
struct MessageStartInner {
    id: String,
    #[serde(default)]
    usage: Option<MessageStartUsage>,
}
#[derive(Deserialize)]
struct MessageStartUsage {
    #[serde(default)]
    input_tokens: Option<u32>,
}

#[derive(Deserialize)]
struct ContentBlockStartEvent {
    index: u32,
    content_block: ContentBlockStartInner,
}
#[derive(Deserialize)]
struct ContentBlockStartInner {
    #[serde(rename = "type")]
    block_type: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct ContentBlockDeltaEvent {
    index: u32,
    delta: ContentBlockDeltaInner,
}
#[derive(Deserialize)]
#[serde(tag = "type")]
enum ContentBlockDeltaInner {
    #[serde(rename = "text_delta")]
    TextDelta { text: String },
    #[serde(rename = "input_json_delta")]
    InputJsonDelta { partial_json: String },
    /// `thinking_delta`, `signature_delta` and any later delta type: requests
    /// are single-turn, so thinking is never sent back and can be dropped.
    #[serde(other)]
    Ignored,
}

#[derive(Deserialize)]
struct ContentBlockStopEvent {
    index: u32,
}

#[derive(Deserialize)]
struct MessageDeltaEvent {
    delta: MessageDeltaInner,
    #[serde(default)]
    usage: Option<MessageDeltaUsage>,
}
#[derive(Deserialize)]
struct MessageDeltaInner {
    #[serde(default)]
    stop_reason: Option<String>,
}
#[derive(Deserialize)]
struct MessageDeltaUsage {
    #[serde(default)]
    output_tokens: Option<u32>,
}

#[derive(Deserialize)]
struct ErrorEvent {
    error: ErrorInner,
}
#[derive(Deserialize)]
struct ErrorInner {
    #[serde(rename = "type")]
    kind: String,
    message: String,
}

enum Block {
    Text,
    ToolUse {
        id: String,
        name: String,
        json_buf: String,
    },
}

fn map_stop_reason(reason: Option<&str>) -> StopReason {
    match reason {
        Some("max_tokens") => StopReason::MaxTokens,
        Some("tool_use") => StopReason::ToolUse,
        Some("end_turn" | "stop_sequence") | None => StopReason::EndTurn,
        Some(other) => StopReason::Other(other.to_string()),
    }
}

fn classify_error(kind: &str, message: &str, retry_after: Option<Duration>) -> ProviderError {
    match kind {
        "authentication_error" | "permission_error" => ProviderError::Auth(message.to_string()),
        "rate_limit_error" => ProviderError::RateLimit {
            retry_after: retry_after.unwrap_or(Duration::from_secs(5)),
        },
        "invalid_request_error"
            if message.to_ascii_lowercase().contains("context")
                || message.to_ascii_lowercase().contains("too long") =>
        {
            ProviderError::ContextTooLong
        }
        "overloaded_error" => ProviderError::Network(message.to_string()),
        "credits_exhausted" => ProviderError::Refused(
            "You're out of starter credits. Add your own API key in Settings to keep going.".into(),
        ),
        "credits_not_enabled" => {
            ProviderError::Refused("Starter credits are off. Turn them on in Settings.".into())
        }
        other => ProviderError::BadResponse(format!("{other}: {message}")),
    }
}

fn credits_error(err: AccountError) -> ProviderError {
    match err {
        AccountError::SignedOut => {
            ProviderError::Refused("Sign in again in Settings to use starter credits.".into())
        }
        AccountError::Net(net) => net.into(),
        AccountError::RateLimited => ProviderError::RateLimit {
            retry_after: Duration::from_secs(60),
        },
        AccountError::Secrets(_) => {
            ProviderError::SecretUnavailable("Hamnava couldn't use the system keychain.".into())
        }
        AccountError::NotConfigured => {
            ProviderError::Refused("Starter credits aren't available in this build.".into())
        }
        AccountError::InvalidCode | AccountError::Rejected(_) | AccountError::BadResponse(_) => {
            ProviderError::Network("Couldn't reach your Hamnava account. Try again.".into())
        }
    }
}

fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .map(Duration::from_secs)
}

/// Decodes an Anthropic SSE byte stream into `ChatEvent`s. Factored out
/// of `complete()` so it can run against a captured fixture as well as a
/// live `reqwest::Response::bytes_stream()` — see
/// [`parse_fixture_for_testing`] and `tests/stream_parsers.rs` (§11
/// "Integration | Provider stream parsers").
pub fn sse_events(
    byte_stream: impl futures_core::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
) -> BoxStream<'static, Result<ChatEvent, ProviderError>> {
    let stream = async_stream::try_stream! {
        let es = byte_stream.eventsource();
        futures_util::pin_mut!(es);
        let mut blocks: HashMap<u32, Block> = HashMap::new();
        let mut input_tokens = 0u32;
        let mut pending_stop_reason: Option<StopReason> = None;

        while let Some(frame) = es.next().await {
            let frame = frame.map_err(|err| ProviderError::BadResponse(format!("SSE decode: {err}")))?;
            match frame.event.as_str() {
                "message_start" => {
                    let parsed: MessageStartEvent = serde_json::from_str(&frame.data)
                        .map_err(|err| ProviderError::BadResponse(format!("message_start decode: {err}")))?;
                    input_tokens = parsed.message.usage.and_then(|u| u.input_tokens).unwrap_or(0);
                    yield ChatEvent::Started { message_id: parsed.message.id };
                }
                "content_block_start" => {
                    let parsed: ContentBlockStartEvent = serde_json::from_str(&frame.data)
                        .map_err(|err| ProviderError::BadResponse(format!("content_block_start decode: {err}")))?;
                    let block = if parsed.content_block.block_type == "tool_use" {
                        Block::ToolUse {
                            id: parsed.content_block.id.unwrap_or_default(),
                            name: parsed.content_block.name.unwrap_or_default(),
                            json_buf: String::new(),
                        }
                    } else {
                        Block::Text
                    };
                    blocks.insert(parsed.index, block);
                }
                "content_block_delta" => {
                    let parsed: ContentBlockDeltaEvent = serde_json::from_str(&frame.data)
                        .map_err(|err| ProviderError::BadResponse(format!("content_block_delta decode: {err}")))?;
                    match parsed.delta {
                        ContentBlockDeltaInner::TextDelta { text } => yield ChatEvent::TextDelta { text },
                        ContentBlockDeltaInner::InputJsonDelta { partial_json } => {
                            if let Some(Block::ToolUse { json_buf, .. }) = blocks.get_mut(&parsed.index) {
                                json_buf.push_str(&partial_json);
                            }
                        }
                        ContentBlockDeltaInner::Ignored => {}
                    }
                }
                "content_block_stop" => {
                    let parsed: ContentBlockStopEvent = serde_json::from_str(&frame.data)
                        .map_err(|err| ProviderError::BadResponse(format!("content_block_stop decode: {err}")))?;
                    if let Some(Block::ToolUse { id, name, json_buf }) = blocks.remove(&parsed.index) {
                        let input: serde_json::Value = if json_buf.is_empty() {
                            serde_json::json!({})
                        } else {
                            serde_json::from_str(&json_buf)
                                .map_err(|err| ProviderError::BadResponse(format!("tool_use JSON decode: {err}")))?
                        };
                        yield ChatEvent::ToolCall { id, name, input };
                    }
                }
                "message_delta" => {
                    let parsed: MessageDeltaEvent = serde_json::from_str(&frame.data)
                        .map_err(|err| ProviderError::BadResponse(format!("message_delta decode: {err}")))?;
                    pending_stop_reason = Some(map_stop_reason(parsed.delta.stop_reason.as_deref()));
                    if let Some(usage) = parsed.usage {
                        yield ChatEvent::Usage(Usage {
                            input_tokens,
                            output_tokens: usage.output_tokens.unwrap_or(0),
                        });
                    }
                }
                "message_stop" => {
                    yield ChatEvent::Done {
                        stop_reason: pending_stop_reason.take().unwrap_or(StopReason::EndTurn),
                    };
                    return;
                }
                "ping" => {}
                "error" => {
                    let parsed: ErrorEvent = serde_json::from_str(&frame.data)
                        .map_err(|err| ProviderError::BadResponse(format!("error event decode: {err}")))?;
                    Err(classify_error(&parsed.error.kind, &parsed.error.message, None))?;
                }
                other => {
                    tracing::debug!(event = other, "unhandled anthropic SSE event");
                }
            }
        }
    };
    Box::pin(stream)
}

#[async_trait::async_trait]
impl Provider for AnthropicProvider {
    fn id(&self) -> ProviderId {
        match self.route {
            Route::Direct { .. } => ProviderId::Anthropic,
            Route::Credits(_) => ProviderId::Credits,
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            vision: true,
            tools: true,
            streaming: true,
            max_context: MAX_CONTEXT,
        }
    }

    fn data_leaves_device(&self) -> bool {
        true
    }

    async fn complete(
        &self,
        req: ChatRequest,
    ) -> Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError> {
        let (auth_header, auth_value) = self.credential().await?;
        let host = self.host()?;
        let mut bytes = body::head(&self.model, &self.effort, &ChatPrefix::of(&req))?;
        bytes.extend(body::tail(&req)?);
        let headers = [
            (auth_header, auth_value.expose()),
            ("anthropic-version", ANTHROPIC_VERSION),
        ];

        let response = self
            .net
            .post_json_with_headers(&host, &bytes, &headers)
            .await?;
        // `auth_value` (a `Secret`) drops — and zeroizes — at the end of this
        // function; it is not held any longer than the request that
        // needs it.

        reply(response).await
    }

    async fn prepare(&self, prefix: ChatPrefix) -> Option<Box<dyn PreparedChat>> {
        match held::hold(self, &prefix, held::Pacing::DEFAULT).await {
            Ok(request) => Some(Box::new(request)),
            Err(error) => {
                tracing::debug!(%error, "could not open the LLM request ahead of the turn");
                None
            }
        }
    }
}

/// The reply stream of a request whose response headers have arrived.
async fn reply(
    response: reqwest::Response,
) -> Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError> {
    if !response.status().is_success() {
        let retry_after = parse_retry_after(response.headers());
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(match serde_json::from_str::<ErrorEvent>(&text) {
            Ok(body) => classify_error(&body.error.kind, &body.error.message, retry_after),
            Err(_) => ProviderError::BadResponse(format!("HTTP {status}: {text}")),
        });
    }

    Ok(sse_events(response.bytes_stream()))
}

/// Test-only entry point: `tests/stream_parsers.rs` (Task 11) uses this
/// to drive this module's parser directly against a captured fixture,
/// without a live HTTP response.
#[cfg(any(test, feature = "testing"))]
pub fn parse_fixture_for_testing(
    byte_stream: impl futures_core::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
) -> BoxStream<'static, Result<ChatEvent, ProviderError>> {
    sse_events(byte_stream)
}

#[cfg(test)]
mod tests {
    #[test]
    fn credits_account_errors_cannot_leak_server_text() {
        for error in [
            AccountError::Rejected("private server response".into()),
            AccountError::BadResponse("private server response".into()),
        ] {
            assert!(!credits_error(error)
                .to_string()
                .contains("private server response"));
        }
    }

    #[test]
    fn credits_errors_become_curated_refusals() {
        assert!(matches!(
            classify_error("credits_exhausted", "x", None),
            ProviderError::Refused(m) if m.contains("out of starter credits")
        ));
        assert!(matches!(
            classify_error("credits_not_enabled", "x", None),
            ProviderError::Refused(m) if m.contains("Turn them on in Settings")
        ));
    }
    use super::*;

    #[test]
    fn thinking_and_signature_deltas_decode_as_ignored() {
        for delta in [
            r#"{"type":"thinking_delta","thinking":"hmm"}"#,
            r#"{"type":"signature_delta","signature":"abc"}"#,
        ] {
            let event: ContentBlockDeltaEvent =
                serde_json::from_str(&format!(r#"{{"index":0,"delta":{delta}}}"#)).unwrap();
            assert!(matches!(event.delta, ContentBlockDeltaInner::Ignored));
        }
    }

    #[test]
    fn map_stop_reason_covers_the_documented_values() {
        assert_eq!(map_stop_reason(Some("end_turn")), StopReason::EndTurn);
        assert_eq!(map_stop_reason(Some("max_tokens")), StopReason::MaxTokens);
        assert_eq!(map_stop_reason(Some("tool_use")), StopReason::ToolUse);
    }

    #[test]
    fn classify_error_maps_authentication_error_to_auth() {
        assert!(matches!(
            classify_error("authentication_error", "bad key", None),
            ProviderError::Auth(_)
        ));
    }

    #[test]
    fn classify_error_maps_rate_limit_error_with_retry_after() {
        let err = classify_error(
            "rate_limit_error",
            "slow down",
            Some(Duration::from_secs(30)),
        );
        assert!(
            matches!(err, ProviderError::RateLimit { retry_after } if retry_after == Duration::from_secs(30))
        );
    }
}
