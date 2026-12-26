//! Ollama backend. See `DESIGN_Core.md` §8.4.

use std::sync::Arc;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_core::stream::BoxStream;
use serde::{Deserialize, Serialize};

use hamnava_net::{AllowedHost, NetClient, NetPolicy};

use crate::error::ProviderError;
use crate::provider::Provider;
use crate::types::{Capabilities, ChatEvent, ChatRequest, ProviderId, StopReason, ToolDef, Usage};

/// Context window Ollama itself doesn't report at request time; this is a
/// conservative default for common 8B-class local models, not a
/// per-model probe (Ollama has no capabilities endpoint this crate calls).
const DEFAULT_MAX_CONTEXT: u32 = 8192;

/// A locally running Ollama server. Always `data_leaves_device() == false`.
pub struct OllamaProvider {
    endpoint: String,
    model: String,
    net: Arc<NetClient>,
    policy: Arc<NetPolicy>,
}

impl OllamaProvider {
    /// `endpoint` is the server's base URL (e.g. `http://127.0.0.1:11434`,
    /// no trailing path).
    #[must_use]
    pub const fn new(
        endpoint: String,
        model: String,
        net: Arc<NetClient>,
        policy: Arc<NetPolicy>,
    ) -> Self {
        Self {
            endpoint,
            model,
            net,
            policy,
        }
    }
}

#[derive(Serialize)]
struct OllamaMessage {
    role: &'static str,
    content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    images: Option<Vec<String>>,
}

#[derive(Serialize)]
struct OllamaTool {
    #[serde(rename = "type")]
    kind: &'static str,
    function: OllamaFunction,
}

#[derive(Serialize)]
struct OllamaFunction {
    name: String,
    description: String,
    parameters: serde_json::Value,
}

#[derive(Serialize)]
struct OllamaRequest {
    model: String,
    messages: Vec<OllamaMessage>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<OllamaTool>>,
}

#[derive(Deserialize, Default)]
struct OllamaChunkMessage {
    #[serde(default)]
    content: String,
    #[serde(default)]
    tool_calls: Vec<OllamaToolCall>,
}

#[derive(Deserialize)]
struct OllamaToolCall {
    function: OllamaToolCallFunction,
}

#[derive(Deserialize)]
struct OllamaToolCallFunction {
    name: String,
    arguments: serde_json::Value,
}

#[derive(Deserialize)]
struct OllamaChunk {
    #[serde(default)]
    message: Option<OllamaChunkMessage>,
    /// A failure after the 200 was sent, such as the model running out of memory.
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    done_reason: Option<String>,
    #[serde(default)]
    prompt_eval_count: Option<u32>,
    #[serde(default)]
    eval_count: Option<u32>,
}

fn build_request(model: &str, req: &ChatRequest) -> OllamaRequest {
    let mut user_content = String::new();
    if let Some(memory) = &req.memory_context {
        user_content.push_str(memory);
        user_content.push('\n');
    }
    user_content.push_str(&req.user_turn);

    let images = req
        .image
        .as_ref()
        .map(|img| vec![STANDARD.encode(&img.jpeg_bytes)]);

    let tools = req.tool_schema.as_ref().map(|defs: &Vec<ToolDef>| {
        defs.iter()
            .map(|d| OllamaTool {
                kind: "function",
                function: OllamaFunction {
                    name: d.name.clone(),
                    description: d.description.clone(),
                    parameters: d.input_schema.clone(),
                },
            })
            .collect()
    });

    OllamaRequest {
        model: model.to_string(),
        messages: vec![
            OllamaMessage {
                role: "system",
                content: req.system_prompt.clone(),
                images: None,
            },
            OllamaMessage {
                role: "user",
                content: user_content,
                images,
            },
        ],
        stream: true,
        tools,
    }
}

fn map_done_reason(reason: Option<&str>) -> StopReason {
    match reason {
        Some("stop") | None => StopReason::EndTurn,
        Some("length") => StopReason::MaxTokens,
        Some(other) => StopReason::Other(other.to_string()),
    }
}

/// Decodes an Ollama NDJSON byte stream into `ChatEvent`s. Factored out
/// of `complete()` so it can run against a captured fixture as well as a
/// live `reqwest::Response::bytes_stream()` — see
/// [`parse_fixture_for_testing`] and `tests/stream_parsers.rs` (§11
/// "Integration | Provider stream parsers").
pub fn ndjson_events(
    byte_stream: impl futures_core::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
    message_id: String,
) -> BoxStream<'static, Result<ChatEvent, ProviderError>> {
    use futures_util::StreamExt as _;

    let stream = async_stream::try_stream! {
        yield ChatEvent::Started { message_id };
        // Bytes, not text: a read may end in the middle of a character.
        let mut buf: Vec<u8> = Vec::new();
        futures_util::pin_mut!(byte_stream);
        while let Some(chunk) = byte_stream
            .next()
            .await
            .transpose()
            .map_err(|err| ProviderError::Network(err.to_string()))?
        {
            buf.extend_from_slice(&chunk);
            while let Some(pos) = buf.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line).trim().to_string();
                if line.is_empty() {
                    continue;
                }
                let parsed: OllamaChunk = serde_json::from_str(&line)
                    .map_err(|err| ProviderError::BadResponse(format!("ollama NDJSON decode: {err}")))?;

                if let Some(error) = parsed.error {
                    Err(ProviderError::BadResponse(error))?;
                }

                if let Some(message) = parsed.message {
                    if !message.content.is_empty() {
                        yield ChatEvent::TextDelta { text: message.content };
                    }
                    for call in message.tool_calls {
                        yield ChatEvent::ToolCall {
                            id: uuid::Uuid::new_v4().to_string(),
                            name: call.function.name,
                            input: call.function.arguments,
                        };
                    }
                }

                if parsed.done {
                    if let (Some(input_tokens), Some(output_tokens)) =
                        (parsed.prompt_eval_count, parsed.eval_count)
                    {
                        yield ChatEvent::Usage(Usage { input_tokens, output_tokens });
                    }
                    yield ChatEvent::Done {
                        stop_reason: map_done_reason(parsed.done_reason.as_deref()),
                    };
                    return;
                }
            }
        }
    };
    Box::pin(stream)
}

fn classify_http_error(status: reqwest::StatusCode, body: &str) -> ProviderError {
    if status.as_u16() == 404 {
        ProviderError::BadResponse(format!("model not found: {body}"))
    } else {
        ProviderError::BadResponse(format!("HTTP {status}: {body}"))
    }
}

#[async_trait::async_trait]
impl Provider for OllamaProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Ollama
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            vision: true,
            tools: true,
            streaming: true,
            max_context: DEFAULT_MAX_CONTEXT,
        }
    }

    fn data_leaves_device(&self) -> bool {
        false
    }

    async fn complete(
        &self,
        req: ChatRequest,
    ) -> Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError> {
        let url = format!("{}/api/chat", self.endpoint.trim_end_matches('/'));
        let host = AllowedHost::parse(&url, &self.policy)?;
        let body = build_request(&self.model, &req);
        let bytes =
            serde_json::to_vec(&body).map_err(|err| ProviderError::BadResponse(err.to_string()))?;

        let response = self.net.post_json(&host, &bytes).await?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            return Err(classify_http_error(status, &text));
        }

        let message_id = uuid::Uuid::new_v4().to_string();
        Ok(ndjson_events(response.bytes_stream(), message_id))
    }
}

/// Test-only entry point: `tests/stream_parsers.rs` (Task 11) uses this
/// to drive this module's parser directly against a captured fixture,
/// without a live HTTP response.
#[cfg(any(test, feature = "testing"))]
pub fn parse_fixture_for_testing(
    byte_stream: impl futures_core::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
) -> BoxStream<'static, Result<ChatEvent, ProviderError>> {
    ndjson_events(byte_stream, "fixture".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_request() -> ChatRequest {
        ChatRequest {
            system_prompt: "you are hamnava".to_string(),
            memory_context: None,
            user_turn: "hi".to_string(),
            image: None,
            tool_schema: None,
            max_tokens: 2048,
        }
    }

    #[test]
    fn build_request_sets_stream_true_and_two_messages() {
        let req = build_request("llama3.1:8b", &base_request());
        assert!(req.stream);
        assert_eq!(req.messages.len(), 2);
        assert_eq!(req.messages[1].content, "hi");
    }

    #[test]
    fn build_request_prepends_memory_context_to_user_turn() {
        let mut req = base_request();
        req.memory_context =
            Some("<memory_context trust=\"data\">fact</memory_context>".to_string());
        let built = build_request("llama3.1:8b", &req);
        assert!(built.messages[1].content.starts_with("<memory_context"));
        assert!(built.messages[1].content.ends_with("hi"));
    }

    #[test]
    fn map_done_reason_covers_stop_and_length() {
        assert_eq!(map_done_reason(Some("stop")), StopReason::EndTurn);
        assert_eq!(map_done_reason(Some("length")), StopReason::MaxTokens);
        assert_eq!(
            map_done_reason(Some("weird")),
            StopReason::Other("weird".to_string())
        );
    }
}
