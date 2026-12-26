//! OpenAI-compatible backend (`OpenAI`, Groq, Together, LM Studio, vLLM).
//! See `DESIGN_Core.md` §8.4.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use eventsource_stream::Eventsource;
use futures_core::stream::BoxStream;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};

use hamnava_net::{AllowedHost, NetClient, NetPolicy};
use hamnava_secrets::{SecretKey, SecretStore};

use crate::error::ProviderError;
use crate::openai_responses;
use crate::provider::Provider;
use crate::types::{Capabilities, ChatEvent, ChatRequest, ProviderId, StopReason, ToolDef, Usage};

/// Conservative default; this family of APIs has no standard capabilities
/// endpoint this crate calls, and the configured model varies per
/// deployment (`OpenAI`, Groq, a self-hosted vLLM all differ).
const DEFAULT_MAX_CONTEXT: u32 = 128_000;
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;

/// Extra output tokens for a request at `effort`. Thinking counts against the
/// reply limit, so without them a hard request can end before it answers.
pub const fn thinking_headroom(effort: &str) -> u32 {
    // `none` and `low` fit in the reply budget; "medium" and "high" do not.
    match effort.as_bytes() {
        b"none" | b"low" => 0,
        _ => 16_000,
    }
}

/// Any OpenAI-compatible HTTP API. `data_leaves_device()` reflects
/// whether `base_url`'s host is loopback, decided once at construction —
/// see [`Self::new`].
pub struct OpenAiCompatProvider {
    base_url: String,
    model: String,
    fast: bool,
    effort: Option<&'static str>,
    net: Arc<NetClient>,
    policy: Arc<NetPolicy>,
    secrets: Arc<dyn SecretStore>,
    data_leaves_device: bool,
    /// Set once chat completions has asked for the Responses API for tool
    /// requests, so later ones skip the round-trips that would fail.
    tools_need_responses: AtomicBool,
}

impl OpenAiCompatProvider {
    /// `fast` asks `OpenAI` for priority processing; other hosts never see it.
    ///
    /// `base_url` has no trailing path (e.g. `https://api.openai.com/v1`
    /// or `http://127.0.0.1:1234/v1` for a local LM Studio instance).
    ///
    /// `data_leaves_device()`'s answer is fixed at construction time by
    /// inspecting `base_url`'s host here, not recomputed per request —
    /// this crate cannot call `hamnava_net`'s `is_loopback_literal`
    /// (it's `pub(crate)` to that crate, not part of its public API), so
    /// this constructor duplicates the same minimal loopback-literal
    /// check locally. Small, deliberate duplication, same reasoning as
    /// this plan's `ProviderId` duplication in Global Constraints —
    /// flagged in Self-Review Notes rather than exposing a new public
    /// `hamnava-net` API for one call site.
    #[must_use]
    pub fn new(
        base_url: String,
        model: String,
        fast: bool,
        net: Arc<NetClient>,
        policy: Arc<NetPolicy>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        let data_leaves_device = !is_loopback_base_url(&base_url);
        Self {
            base_url,
            model,
            fast,
            effort: None,
            net,
            policy,
            secrets,
            data_leaves_device,
            tools_need_responses: AtomicBool::new(false),
        }
    }

    /// Requests `effort` (`"none"`, `"low"`, `"medium"` or `"high"`) on every
    /// call. `None` keeps the defaults. A model that refuses it is asked
    /// again without it.
    #[must_use]
    pub const fn with_effort(mut self, effort: Option<&'static str>) -> Self {
        self.effort = effort;
        self
    }
}

fn is_loopback_base_url(base_url: &str) -> bool {
    url::Url::parse(base_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|host| {
            host == "localhost"
                || host
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        })
}

#[derive(Serialize)]
struct Message {
    role: &'static str,
    content: Vec<ContentPart>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ContentPart {
    Text {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        cache_control: Option<CacheControl>,
    },
    ImageUrl {
        image_url: ImageUrl,
    },
}

#[derive(Serialize)]
struct CacheControl {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct ImageUrl {
    url: String,
    /// "auto" may pick the 512 px low-detail path, which can't read screen text.
    detail: &'static str,
}

#[derive(Serialize)]
struct Tool {
    #[serde(rename = "type")]
    kind: &'static str,
    function: Function,
}

#[derive(Serialize)]
struct Function {
    name: String,
    description: String,
    parameters: serde_json::Value,
}

#[derive(Serialize)]
struct Request {
    model: String,
    messages: Vec<Message>,
    stream: bool,
    #[serde(flatten)]
    token_limit: TokenLimit,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<Tool>>,
    /// `"priority"` for fast mode; omitted otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    service_tier: Option<&'static str>,
    /// The thinking level the user chose; dropped if the server refuses it.
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'static str>,
}

#[derive(Clone, Copy, Serialize)]
enum TokenLimit {
    #[serde(rename = "max_tokens")]
    Legacy(u32),
    #[serde(rename = "max_completion_tokens")]
    Completion(u32),
}

impl TokenLimit {
    fn for_endpoint(base_url: &str, limit: u32) -> Self {
        if is_openai(base_url) {
            Self::Completion(limit)
        } else {
            Self::Legacy(limit)
        }
    }

    const fn plus(self, extra: u32) -> Self {
        match self {
            Self::Legacy(limit) => Self::Legacy(limit.saturating_add(extra)),
            Self::Completion(limit) => Self::Completion(limit.saturating_add(extra)),
        }
    }

    const fn less(self, extra: u32) -> Self {
        match self {
            Self::Legacy(limit) => Self::Legacy(limit.saturating_sub(extra)),
            Self::Completion(limit) => Self::Completion(limit.saturating_sub(extra)),
        }
    }

    const fn parameter(self) -> &'static str {
        match self {
            Self::Legacy(_) => "max_tokens",
            Self::Completion(_) => "max_completion_tokens",
        }
    }

    const fn alternate(self) -> Self {
        match self {
            Self::Legacy(limit) => Self::Completion(limit),
            Self::Completion(limit) => Self::Legacy(limit),
        }
    }
}

fn is_openai(base_url: &str) -> bool {
    url::Url::parse(base_url).is_ok_and(|url| url.host_str() == Some("api.openai.com"))
}

/// The `OpenAI` priority tier; compatible servers may reject the field, so only `OpenAI` gets it.
fn service_tier(base_url: &str, fast: bool) -> Option<&'static str> {
    (fast && is_openai(base_url)).then_some("priority")
}

fn build_request(base_url: &str, model: &str, req: &ChatRequest) -> Request {
    let mut content = Vec::new();
    let mut text = String::new();
    if let Some(memory) = &req.memory_context {
        text.push_str(memory);
        text.push('\n');
    }
    text.push_str(&req.user_turn);
    content.push(ContentPart::Text {
        text,
        cache_control: None,
    });
    if let Some(image) = &req.image {
        content.push(ContentPart::ImageUrl {
            image_url: ImageUrl {
                url: format!(
                    "data:image/jpeg;base64,{}",
                    STANDARD.encode(&image.jpeg_bytes)
                ),
                detail: "high",
            },
        });
    }

    let tools = req.tool_schema.as_ref().map(|defs: &Vec<ToolDef>| {
        defs.iter()
            .map(|d| Tool {
                kind: "function",
                function: Function {
                    name: d.name.clone(),
                    description: d.description.clone(),
                    parameters: d.input_schema.clone(),
                },
            })
            .collect()
    });

    Request {
        model: model.to_string(),
        messages: vec![
            Message {
                role: "system",
                content: vec![ContentPart::Text {
                    text: req.system_prompt.clone(),
                    // OpenAI and most compatible servers cache automatically.
                    // Only OpenRouter's Anthropic route accepts this extension.
                    cache_control: (model.starts_with("anthropic/")
                        && url::Url::parse(base_url).is_ok_and(|url| {
                            url.scheme() == "https" && url.host_str() == Some("openrouter.ai")
                        }))
                    .then_some(CacheControl { kind: "ephemeral" }),
                }],
            },
            Message {
                role: "user",
                content,
            },
        ],
        stream: true,
        token_limit: TokenLimit::for_endpoint(base_url, req.max_tokens),
        tools,
        service_tier: None,
        reasoning_effort: None,
    }
}

/// Several gateways write `null` where `OpenAI` leaves a field out.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Deserialize)]
struct Chunk {
    #[serde(default, deserialize_with = "null_as_default")]
    choices: Vec<ChunkChoice>,
    #[serde(default)]
    usage: Option<ChunkUsage>,
    /// A failure after the 200 was sent, as `OpenRouter`, vLLM and others report it.
    #[serde(default)]
    error: Option<serde_json::Value>,
}

fn stream_error(error: &serde_json::Value) -> ProviderError {
    let message = error["message"].as_str().or_else(|| error.as_str());
    ProviderError::BadResponse(message.unwrap_or("the provider reported an error").into())
}

#[derive(Deserialize)]
struct ChunkChoice {
    #[serde(default, deserialize_with = "null_as_default")]
    delta: ChunkDelta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize, Default)]
struct ChunkDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    tool_calls: Vec<ChunkToolCall>,
}

#[derive(Deserialize)]
struct ChunkToolCall {
    index: u32,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: ChunkToolCallFunction,
}

#[derive(Deserialize, Default)]
struct ChunkToolCallFunction {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Deserialize)]
struct ChunkUsage {
    #[serde(default)]
    prompt_tokens: Option<u32>,
    #[serde(default)]
    completion_tokens: Option<u32>,
}

fn map_finish_reason(reason: Option<&str>) -> StopReason {
    match reason {
        Some("stop") | None => StopReason::EndTurn,
        Some("length") => StopReason::MaxTokens,
        Some("tool_calls") => StopReason::ToolUse,
        Some("content_filter") => StopReason::ContentFiltered,
        Some(other) => StopReason::Other(other.to_string()),
    }
}

fn classify_http_error(
    status: reqwest::StatusCode,
    retry_after: Option<Duration>,
    body: &str,
) -> ProviderError {
    match status.as_u16() {
        401 | 403 => ProviderError::Auth(body.to_string()),
        429 => ProviderError::RateLimit {
            retry_after: retry_after.unwrap_or(Duration::from_secs(5)),
        },
        400 if body.to_ascii_lowercase().contains("context")
            || body.to_ascii_lowercase().contains("maximum") =>
        {
            ProviderError::ContextTooLong
        }
        _ => ProviderError::BadResponse(format!("HTTP {status}: {body}")),
    }
}

// Only an explicit pre-stream parameter rejection is safe to replay. Never
// replay a successful response, tool-call stream, quota failure, or context error.
fn is_token_parameter_rejection(status: reqwest::StatusCode, body: &str, parameter: &str) -> bool {
    if !matches!(status.as_u16(), 400 | 422) {
        return false;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    let error = &value["error"];
    if error["code"] == "context_length_exceeded" {
        return false;
    }
    let message = error["message"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let matches_parameter = error["param"]
        .as_str()
        .map_or_else(|| message.contains(parameter), |name| name == parameter);
    matches_parameter
        && (error["code"] == "unsupported_parameter"
            || error["code"] == "unknown_parameter"
            || [
                "unsupported parameter",
                "unknown parameter",
                "unrecognized request argument",
                "not supported",
            ]
            .iter()
            .any(|phrase| message.contains(phrase)))
}

/// `OpenAI` answers a known parameter with a value the model can't take
/// (e.g. `reasoning_effort: "none"` on an older reasoning model) this way.
fn is_unsupported_value(status: reqwest::StatusCode, body: &str, parameter: &str) -> bool {
    if status.as_u16() != 400 {
        return false;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    let error = &value["error"];
    error["code"] == "unsupported_value"
        && (error["param"] == parameter
            || error["message"]
                .as_str()
                .is_some_and(|message| message.contains(parameter)))
}

async fn read_error_body(response: reqwest::Response) -> Result<String, ProviderError> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_ERROR_BODY_BYTES as u64)
    {
        return Err(ProviderError::BadResponse(
            "provider error response exceeded its size limit".into(),
        ));
    }
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(hamnava_net::NetError::from)?;
        if body
            .len()
            .checked_add(chunk.len())
            .map_or(true, |length| length > MAX_ERROR_BODY_BYTES)
        {
            return Err(ProviderError::BadResponse(
                "provider error response exceeded its size limit".into(),
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .map(Duration::from_secs)
}

/// Accumulated tool-call fragments, keyed by `choices[].delta.tool_calls[].index`.
struct ToolAccumulator {
    id: String,
    name: String,
    arguments: String,
}

/// Turns accumulated tool-call fragments into `ChatEvent::ToolCall`s, in
/// `index` order.
fn drain_tool_calls(
    tool_calls: &mut BTreeMap<u32, ToolAccumulator>,
) -> Result<Vec<ChatEvent>, ProviderError> {
    std::mem::take(tool_calls)
        .into_values()
        .map(|acc| {
            let input: serde_json::Value = if acc.arguments.is_empty() {
                serde_json::json!({})
            } else {
                serde_json::from_str(&acc.arguments).map_err(|err| {
                    ProviderError::BadResponse(format!("tool_calls JSON decode: {err}"))
                })?
            };
            Ok(ChatEvent::ToolCall {
                id: acc.id,
                name: acc.name,
                input,
            })
        })
        .collect()
}

/// Decodes an OpenAI-compatible SSE byte stream into `ChatEvent`s.
/// Factored out of `complete()` so it can run against a captured fixture
/// as well as a live `reqwest::Response::bytes_stream()` — see
/// [`parse_fixture_for_testing`] and `tests/stream_parsers.rs` (§11
/// "Integration | Provider stream parsers").
pub fn sse_events(
    byte_stream: impl futures_core::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
) -> BoxStream<'static, Result<ChatEvent, ProviderError>> {
    let stream = async_stream::try_stream! {
        let es = byte_stream.eventsource();
        futures_util::pin_mut!(es);
        let message_id = uuid::Uuid::new_v4().to_string();
        yield ChatEvent::Started { message_id };

        let mut tool_calls: BTreeMap<u32, ToolAccumulator> = BTreeMap::new();
        let mut emitted_calls = false;
        let mut input_tokens = 0u32;
        let mut output_tokens = 0u32;

        while let Some(frame) = es.next().await {
            let frame = frame.map_err(|err| ProviderError::BadResponse(format!("SSE decode: {err}")))?;
            // OpenAI-compatible SSE terminates with the literal string
            // `[DONE]`, not a JSON object — must be checked before
            // attempting `serde_json::from_str`.
            if frame.data.trim() == "[DONE]" {
                break;
            }

            let parsed: Chunk = serde_json::from_str(&frame.data)
                .map_err(|err| ProviderError::BadResponse(format!("chunk decode: {err}")))?;

            if let Some(error) = &parsed.error {
                Err(stream_error(error))?;
            }
            if let Some(usage) = parsed.usage {
                input_tokens = usage.prompt_tokens.unwrap_or(input_tokens);
                output_tokens = usage.completion_tokens.unwrap_or(output_tokens);
            }

            let Some(choice) = parsed.choices.into_iter().next() else { continue };

            if let Some(text) = choice.delta.content.filter(|t| !t.is_empty()) {
                yield ChatEvent::TextDelta { text };
            }
            for call in choice.delta.tool_calls {
                // Calls stream one index at a time, so a new index means
                // the earlier ones are whole: emit them now, not at the end.
                let mut later = tool_calls.split_off(&call.index);
                std::mem::swap(&mut tool_calls, &mut later);
                for done in drain_tool_calls(&mut later)? {
                    emitted_calls = true;
                    yield done;
                }
                let entry = tool_calls.entry(call.index).or_insert_with(|| ToolAccumulator {
                    id: String::new(),
                    name: String::new(),
                    arguments: String::new(),
                });
                if let Some(id) = call.id {
                    entry.id = id;
                }
                if let Some(name) = call.function.name {
                    entry.name = name;
                }
                if let Some(fragment) = call.function.arguments {
                    entry.arguments.push_str(&fragment);
                }
            }

            if let Some(reason) = choice.finish_reason {
                // Several compat backends (vLLM, llama.cpp, Ollama) stream
                // tool_calls deltas and then finish with "stop"; emit what
                // was accumulated regardless of the reported reason.
                let calls = drain_tool_calls(&mut tool_calls)?;
                let stop_reason = if calls.is_empty() && !emitted_calls {
                    map_finish_reason(Some(&reason))
                } else {
                    StopReason::ToolUse
                };
                for call in calls {
                    yield call;
                }
                if input_tokens > 0 || output_tokens > 0 {
                    yield ChatEvent::Usage(Usage { input_tokens, output_tokens });
                }
                yield ChatEvent::Done { stop_reason };
                return;
            }
        }
        // Stream ended via `[DONE]` without a `finish_reason` on any
        // chunk (a nonconformant backend) — still a normal completion,
        // not an error, and any accumulated tool calls still count.
        let calls = drain_tool_calls(&mut tool_calls)?;
        let stop_reason = if calls.is_empty() && !emitted_calls { StopReason::EndTurn } else { StopReason::ToolUse };
        for call in calls {
            yield call;
        }
        if input_tokens > 0 || output_tokens > 0 {
            yield ChatEvent::Usage(Usage { input_tokens, output_tokens });
        }
        yield ChatEvent::Done { stop_reason };
    };
    Box::pin(stream)
}

#[async_trait::async_trait]
impl Provider for OpenAiCompatProvider {
    fn id(&self) -> ProviderId {
        ProviderId::OpenAiCompat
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
        self.data_leaves_device
    }

    async fn complete(
        &self,
        req: ChatRequest,
    ) -> Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError> {
        // Keychain access is synchronous and, on Linux, drives zbus's own
        // blocking layer — calling it on a Tokio worker panics ("Cannot
        // start a runtime from within a runtime"), so hop to the blocking pool.
        let secrets = Arc::clone(&self.secrets);
        let key = tokio::task::spawn_blocking(move || secrets.require(SecretKey::OpenAiApiKey))
            .await
            .map_err(|err| ProviderError::SecretUnavailable(err.to_string()))??;
        // Users often paste the full endpoint; accept it without doubling the path.
        let base = self.base_url.trim_end_matches('/');
        let base = base.strip_suffix("/chat/completions").unwrap_or(base);
        let auth = format!("Bearer {}", key.expose());
        let headers = [("authorization", auth.as_str())];
        // OpenAI itself always gets the Responses API: it is the one endpoint
        // that takes function tools and reasoning together on every model.
        // Compatible servers rarely implement it, so they stay on chat
        // completions unless one asks for it.
        if is_openai(&self.base_url)
            || (req.tool_schema.is_some() && self.tools_need_responses.load(Ordering::Relaxed))
        {
            return self.complete_with_responses(base, &req, &headers).await;
        }
        let url = format!("{base}/chat/completions");
        let host = AllowedHost::parse(&url, &self.policy)?;
        let mut body = build_request(&self.base_url, &self.model, &req);
        body.service_tier = service_tier(&self.base_url, self.fast);
        if let Some(effort) = self.effort {
            body.reasoning_effort = Some(effort);
            body.token_limit = body.token_limit.plus(thinking_headroom(effort));
        }

        let mut token_limit_retried = false;
        for _ in 0..3 {
            let bytes = serde_json::to_vec(&body)
                .map_err(|err| ProviderError::BadResponse(err.to_string()))?;
            let response = self
                .net
                .post_json_with_headers(&host, &bytes, &headers)
                .await?;
            if response.status().is_success() {
                // Once streaming starts, never retry: agent tool calls may execute.
                return Ok(sse_events(response.bytes_stream()));
            }
            let retry_after = parse_retry_after(response.headers());
            let status = response.status();
            let text = read_error_body(response).await?;
            // A compatible server that takes tools only through the Responses API.
            if body.tools.is_some() && openai_responses::asks_for_responses_api(status, &text) {
                tracing::info!(model = %self.model, "tool request moved to the Responses API");
                self.tools_need_responses.store(true, Ordering::Relaxed);
                return self.complete_with_responses(base, &req, &headers).await;
            }
            // The level is only a wish: whatever the server says about it, ask
            // once more without it.
            if matches!(status.as_u16(), 400 | 422) && text.contains("reasoning") {
                if let Some(effort) = body.reasoning_effort.take() {
                    body.token_limit = body.token_limit.less(thinking_headroom(effort));
                    continue;
                }
            }
            if !token_limit_retried
                && is_token_parameter_rejection(status, &text, body.token_limit.parameter())
            {
                token_limit_retried = true;
                body.token_limit = body.token_limit.alternate();
                continue;
            }
            return Err(classify_http_error(status, retry_after, &text));
        }
        Err(ProviderError::BadResponse(
            "provider rejected both token-limit parameters".into(),
        ))
    }
}

impl OpenAiCompatProvider {
    /// Sends `req` to `OpenAI`'s Responses API under `base`.
    async fn complete_with_responses(
        &self,
        base: &str,
        req: &ChatRequest,
        headers: &[(&str, &str)],
    ) -> Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError> {
        let url = format!("{base}/responses");
        let host = AllowedHost::parse(&url, &self.policy)?;
        let mut body = openai_responses::build_request(&self.model, req);
        body.service_tier = service_tier(&self.base_url, self.fast);
        if let Some(effort) = self.effort {
            body.think(effort);
        }
        loop {
            let bytes = serde_json::to_vec(&body)
                .map_err(|err| ProviderError::BadResponse(err.to_string()))?;
            let response = self
                .net
                .post_json_with_headers(&host, &bytes, headers)
                .await?;
            if response.status().is_success() {
                // Once streaming starts, never retry: agent tool calls may execute.
                return Ok(openai_responses::sse_events(response.bytes_stream()));
            }
            let retry_after = parse_retry_after(response.headers());
            let status = response.status();
            let text = read_error_body(response).await?;
            let refuses_reasoning = ["reasoning", "reasoning.effort"].iter().any(|parameter| {
                is_token_parameter_rejection(status, &text, parameter)
                    || is_unsupported_value(status, &text, parameter)
            });
            if body.reasoning.is_some() && refuses_reasoning {
                body.reasoning = None;
                continue;
            }
            return Err(classify_http_error(status, retry_after, &text));
        }
    }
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
    use super::*;
    use proptest::prelude::*;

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
    fn openrouter_anthropic_caches_the_system_but_not_dynamic_content() {
        let mut request = base_request();
        request.memory_context = Some("recalled memory".into());
        let body = serde_json::to_value(build_request(
            "https://openrouter.ai/api/v1",
            "anthropic/claude-sonnet-4",
            &request,
        ))
        .unwrap();
        assert_eq!(
            body["messages"][0]["content"][0]["cache_control"],
            serde_json::json!({"type": "ephemeral"})
        );
        assert_eq!(
            body["messages"][1]["content"][0]["text"],
            "recalled memory\nhi"
        );
        assert!(body["messages"][1]["content"][0]
            .get("cache_control")
            .is_none());
    }

    #[test]
    fn automatic_caching_and_other_compatible_servers_get_no_cache_extensions() {
        for (endpoint, model) in [
            ("https://api.openai.com/v1", "gpt-4.1-mini"),
            ("https://openrouter.ai/api/v1", "openai/gpt-4.1-mini"),
            ("https://example.com/v1", "anthropic/claude-sonnet-4"),
            (
                "https://openrouter.ai.example.com/v1",
                "anthropic/claude-sonnet-4",
            ),
        ] {
            let body =
                serde_json::to_value(build_request(endpoint, model, &base_request())).unwrap();
            assert!(body["messages"][0]["content"][0]
                .get("cache_control")
                .is_none());
        }
    }

    #[test]
    fn fast_mode_asks_only_openai_for_the_priority_tier() {
        assert_eq!(
            service_tier("https://api.openai.com/v1", true),
            Some("priority")
        );
        assert_eq!(service_tier("https://api.openai.com/v1", false), None);
        assert_eq!(service_tier("https://openrouter.ai/api/v1", true), None);
        assert_eq!(service_tier("http://127.0.0.1:1234/v1", true), None);
        let mut body = build_request("https://api.openai.com/v1", "gpt-5.1", &base_request());
        assert!(serde_json::to_value(&body)
            .unwrap()
            .get("service_tier")
            .is_none());
        body.service_tier = service_tier("https://api.openai.com/v1", true);
        assert_eq!(
            serde_json::to_value(&body).unwrap()["service_tier"],
            "priority"
        );
    }

    #[test]
    fn compatible_tool_requests_carry_no_reasoning_control() {
        let mut request = base_request();
        request.tool_schema = Some(vec![ToolDef {
            name: "t".into(),
            description: "d".into(),
            input_schema: serde_json::json!({"type": "object"}),
        }]);
        assert!(serde_json::to_value(build_request(
            "https://openrouter.ai/api/v1",
            "gpt-6-luna",
            &request
        ))
        .unwrap()
        .get("reasoning_effort")
        .is_none());
        let rejected = r#"{"error":{"code":"unsupported_value","param":"reasoning.effort","message":"Unsupported value: 'reasoning.effort' does not support 'low' with this model."}}"#;
        assert!(is_unsupported_value(
            reqwest::StatusCode::BAD_REQUEST,
            rejected,
            "reasoning.effort"
        ));
        assert!(!is_unsupported_value(
            reqwest::StatusCode::BAD_REQUEST,
            rejected,
            "max_tokens"
        ));
    }

    #[test]
    fn build_request_sets_two_messages_and_max_tokens() {
        let req = build_request("http://localhost:1234/v1", "model", &base_request());
        assert!(req.stream);
        assert_eq!(req.messages.len(), 2);
        let body = serde_json::to_value(req).unwrap();
        assert_eq!(body["max_tokens"], 2048);
    }

    #[test]
    fn official_openai_serializes_completion_budget_for_any_model() {
        for model in ["gpt-4o", "gpt-5.1", "arbitrary-model-id"] {
            for endpoint in [
                "https://api.openai.com/v1",
                "https://api.openai.com/v1/chat/completions/",
            ] {
                let body =
                    serde_json::to_value(build_request(endpoint, model, &base_request())).unwrap();
                assert_eq!(body["max_completion_tokens"], 2048);
                assert!(body.get("max_tokens").is_none());
                assert_eq!(body["model"], model);
            }
        }
    }

    #[test]
    fn compatible_endpoints_keep_their_legacy_token_budget() {
        for endpoint in [
            "https://openrouter.ai/api/v1",
            "http://localhost:1234/v1",
            "https://api.openai.com.example/v1",
        ] {
            let body =
                serde_json::to_value(build_request(endpoint, "model", &base_request())).unwrap();
            assert_eq!(body["max_tokens"], 2048);
            assert!(body.get("max_completion_tokens").is_none());
        }
    }

    #[test]
    fn official_openai_agent_request_preserves_tools_and_screenshot() {
        let mut request = base_request();
        request.max_tokens = 8192;
        request.image = Some(crate::ImagePayload {
            jpeg_bytes: vec![255, 216],
            width: 32,
            height: 32,
        });
        request.tool_schema = Some(vec![ToolDef {
            name: "observe".into(),
            description: "Observe the screen".into(),
            input_schema: serde_json::json!({"type":"object"}),
        }]);
        let body = serde_json::to_value(build_request(
            "https://api.openai.com/v1",
            "gpt-5.1",
            &request,
        ))
        .unwrap();
        assert_eq!(body["max_completion_tokens"], 8192);
        assert!(body.get("max_tokens").is_none());
        assert_eq!(body["tools"][0]["function"]["name"], "observe");
        assert_eq!(body["messages"][1]["content"][1]["type"], "image_url");
    }

    #[test]
    fn modern_token_limit_fallback_serializes_only_the_legacy_parameter() {
        let mut body = build_request("https://api.openai.com/v1", "legacy-model", &base_request());
        assert!(is_token_parameter_rejection(
            reqwest::StatusCode::BAD_REQUEST,
            r#"{"error":{"param":"max_completion_tokens","code":"unsupported_parameter"}}"#,
            body.token_limit.parameter()
        ));
        body.token_limit = body.token_limit.alternate();
        let body = serde_json::to_value(body).unwrap();
        assert_eq!(body["max_tokens"], 2048);
        assert!(body.get("max_completion_tokens").is_none());
    }

    proptest! {
        #[test]
        fn token_budget_serialization_and_fallback_preserve_the_requested_limit(limit in any::<u32>()) {
            for endpoint in ["https://api.openai.com/v1", "http://localhost:1234/v1"] {
                let mut request = base_request();
                request.max_tokens = limit;
                let mut body = build_request(endpoint, "arbitrary-model", &request);
                let original_parameter = body.token_limit.parameter();
                let original = serde_json::to_value(&body).unwrap();
                prop_assert_eq!(original[original_parameter].as_u64(), Some(u64::from(limit)));
                body.token_limit = body.token_limit.alternate();
                let alternate = serde_json::to_value(&body).unwrap();
                prop_assert!(alternate.get(original_parameter).is_none());
                prop_assert_eq!(alternate[body.token_limit.parameter()].as_u64(), Some(u64::from(limit)));
            }
        }

        #[test]
        fn token_fallback_requires_validation_status_and_the_exact_rejected_parameter(
            status in 100_u16..600,
            suffix in ".{0,128}",
        ) {
            let matching = serde_json::json!({"error": {
                "param":"max_tokens", "code":"unsupported_parameter",
                "message":format!("max_tokens is not supported {suffix}")
            }}).to_string();
            let status = reqwest::StatusCode::from_u16(status).unwrap();
            prop_assert_eq!(is_token_parameter_rejection(status, &matching, "max_tokens"),
                matches!(status.as_u16(), 400 | 422));
            prop_assert!(!is_token_parameter_rejection(status, &matching, "max_completion_tokens"));
        }
    }

    #[test]
    fn is_loopback_base_url_accepts_127_0_0_1_and_localhost() {
        assert!(is_loopback_base_url("http://127.0.0.1:1234/v1"));
        assert!(is_loopback_base_url("http://localhost:1234/v1"));
        assert!(!is_loopback_base_url("https://api.openai.com/v1"));
    }

    #[test]
    fn map_finish_reason_covers_the_documented_values() {
        assert_eq!(map_finish_reason(Some("stop")), StopReason::EndTurn);
        assert_eq!(map_finish_reason(Some("length")), StopReason::MaxTokens);
        assert_eq!(map_finish_reason(Some("tool_calls")), StopReason::ToolUse);
    }

    #[test]
    fn classify_http_error_maps_401_to_auth() {
        assert!(matches!(
            classify_http_error(reqwest::StatusCode::UNAUTHORIZED, None, "bad key"),
            ProviderError::Auth(_)
        ));
    }
}
