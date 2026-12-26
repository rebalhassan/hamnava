use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::StreamExt;
use hamnava_net::{AllowedHost, NetClient, NetPolicy};
use hamnava_secrets::Secret;
use reqwest::{header::HeaderMap, Response, StatusCode};
use serde_json::{json, Value};
use url::Url;

use crate::{ModelCatalogSource, ProviderError};

const PROBE_INSTRUCTION: &str = "Describe";
const MAX_MODEL_ID_BYTES: usize = 1_024;
const MAX_PROBE_RESPONSE_BYTES: usize = 1024 * 1024;
const INITIAL_OUTPUT_TOKENS: u32 = 256;
const MAX_OUTPUT_TOKENS: u32 = 1024;
// One token-parameter fallback, one reasoning fallback, and one budget retry.
const MAX_PROBE_ATTEMPTS: usize = 4;

/// Result of checking whether a selected provider model accepts image input.
///
/// # Examples
/// ```
/// use hamnava_llm::VisionProbeError;
///
/// assert!(matches!(
///     VisionProbeError::ImageUnsupported,
///     VisionProbeError::ImageUnsupported
/// ));
/// ```
#[derive(Debug, thiserror::Error)]
pub enum VisionProbeError {
    /// The provider explicitly rejected image input for this model.
    #[error("this model does not support image input")]
    ImageUnsupported,
    /// The probe could not establish support; retrying may succeed.
    #[error("image support could not be verified: {0}")]
    Unverified(#[source] ProviderError),
    /// The provider rejected the request; its response body is never exposed.
    #[error("provider rejected the image check request (HTTP {status})")]
    RequestRejected {
        /// The provider's HTTP status code, without response text or credentials.
        status: u16,
    },
    /// The bounded output budget was exhausted without a usable answer.
    #[error("image check reached its output limit without a usable answer")]
    OutputLimit,
    /// A successful HTTP response did not contain a usable answer.
    #[error("provider returned an incomplete image check response")]
    IncompleteResponse,
}

/// Sends a synthetic image to verify screenshot input for one exact model ID.
///
/// The request contains only a generated 32×32 JPEG and a fixed instruction.
/// Output starts at 256 tokens, with one increase to 1024 on empty truncated
/// output. Compatibility retries are bounded to four requests total. It never
/// includes user screenshots, prompts, memory, or tools.
///
/// # Errors
/// Returns [`VisionProbeError::ImageUnsupported`] only when the provider
/// explicitly rejects image input. Request rejections retain only the HTTP
/// status; empty answers distinguish truncation from incomplete responses.
/// Authentication, rate limits, transport failures, and malformed responses
/// are returned as unverified outcomes.
///
/// # Examples
/// ```no_run
/// # async fn example() -> Result<(), hamnava_llm::VisionProbeError> {
/// use std::sync::Arc;
/// use hamnava_llm::{probe_image_support, ModelCatalogSource};
/// use hamnava_net::NetClient;
///
/// probe_image_support(
///     ModelCatalogSource::Ollama {
///         endpoint: "http://127.0.0.1:11434".into(),
///     },
///     "gemma3:4b".into(),
///     None,
///     Arc::new(NetClient::new().map_err(|error| {
///         hamnava_llm::VisionProbeError::Unverified(
///             hamnava_llm::ProviderError::Network(error.to_string()),
///         )
///     })?),
/// )
/// .await?;
/// # Ok(())
/// # }
/// ```
pub async fn probe_image_support(
    source: ModelCatalogSource,
    model: String,
    credential: Option<Secret>,
    net: std::sync::Arc<NetClient>,
) -> Result<(), VisionProbeError> {
    source.validate().map_err(VisionProbeError::Unverified)?;
    if model.trim().is_empty()
        || model.len() > MAX_MODEL_ID_BYTES
        || model.chars().any(char::is_control)
    {
        return Err(VisionProbeError::Unverified(ProviderError::BadResponse(
            "invalid model identifier".into(),
        )));
    }
    let (url, policy) = probe_target(&source).map_err(VisionProbeError::Unverified)?;
    let host = AllowedHost::parse(url.as_str(), &policy)
        .map_err(|error| VisionProbeError::Unverified(ProviderError::from(error)))?;
    let headers = probe_headers(&source, credential).map_err(VisionProbeError::Unverified)?;
    let jpeg = synthetic_jpeg().map_err(VisionProbeError::Unverified)?;
    let mut sender = NetProbeSender {
        net: &net,
        host,
        headers,
    };

    run_probe(&source, &model, &jpeg, &mut sender).await
}

fn synthetic_jpeg() -> Result<Vec<u8>, ProviderError> {
    let image = image::RgbImage::from_pixel(32, 32, image::Rgb([127, 127, 127]));
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 80)
        .encode_image(&image)
        .map_err(|_| {
            ProviderError::BadResponse("could not generate the synthetic probe image".into())
        })?;
    Ok(bytes)
}

fn probe_target(source: &ModelCatalogSource) -> Result<(Url, NetPolicy), ProviderError> {
    match source {
        ModelCatalogSource::Ollama { endpoint } => {
            Ok((append_path(endpoint, "/api/chat")?, NetPolicy::new(None)?))
        }
        ModelCatalogSource::Anthropic => Ok((
            Url::parse("https://api.anthropic.com/v1/messages")
                .map_err(|_| ProviderError::BadResponse("invalid provider URL".into()))?,
            NetPolicy::new(None)?,
        )),
        ModelCatalogSource::OpenAiCompat { base_url } => {
            let base = strip_chat_completions(base_url);
            Ok((
                append_path(base, "/chat/completions")?,
                NetPolicy::new(Some(base_url))?,
            ))
        }
        ModelCatalogSource::Gemini { config } | ModelCatalogSource::Zai { config } => Ok((
            Url::parse(&config.endpoint)
                .map_err(|_| ProviderError::BadResponse("invalid provider URL".into()))?,
            NetPolicy::custom_endpoint(&config.endpoint)?,
        )),
    }
}

fn append_path(base: &str, suffix: &str) -> Result<Url, ProviderError> {
    let mut url =
        Url::parse(base).map_err(|_| ProviderError::BadResponse("invalid provider URL".into()))?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err(ProviderError::BadResponse(
            "provider endpoint must not contain a query or fragment".into(),
        ));
    }
    let path = format!("{}{suffix}", url.path().trim_end_matches('/'));
    url.set_path(&path);
    Ok(url)
}

fn strip_chat_completions(base_url: &str) -> &str {
    let trimmed = base_url.trim_end_matches('/');
    trimmed.strip_suffix("/chat/completions").unwrap_or(trimmed)
}

fn probe_headers(
    source: &ModelCatalogSource,
    credential: Option<Secret>,
) -> Result<Vec<(String, Secret)>, ProviderError> {
    let mut headers = Vec::new();
    match source {
        ModelCatalogSource::Ollama { .. } => Ok(headers),
        ModelCatalogSource::Anthropic => {
            let key =
                credential.ok_or_else(|| ProviderError::Auth("API key is required".into()))?;
            headers.push(("anthropic-version".into(), Secret::new("2023-06-01".into())));
            headers.push(("x-api-key".into(), key));
            Ok(headers)
        }
        ModelCatalogSource::OpenAiCompat { .. } => {
            let key =
                credential.ok_or_else(|| ProviderError::Auth("API key is required".into()))?;
            headers.push((
                "authorization".into(),
                Secret::new(format!("Bearer {}", key.expose())),
            ));
            Ok(headers)
        }
        ModelCatalogSource::Gemini { config } | ModelCatalogSource::Zai { config } => {
            headers.extend(
                config
                    .headers
                    .iter()
                    .map(|(name, value)| (name.clone(), Secret::new(value.clone()))),
            );
            if !config.auth_header.is_empty() {
                let key =
                    credential.ok_or_else(|| ProviderError::Auth("API key is required".into()))?;
                headers.push((
                    config.auth_header.clone(),
                    Secret::new(format!("{}{}", config.auth_prefix, key.expose())),
                ));
            }
            Ok(headers)
        }
    }
}

struct ProbeResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

#[async_trait::async_trait]
trait ProbeSender {
    async fn send(&mut self, body: Vec<u8>) -> Result<ProbeResponse, ProviderError>;
}

struct NetProbeSender<'a> {
    net: &'a NetClient,
    host: AllowedHost,
    headers: Vec<(String, Secret)>,
}

#[async_trait::async_trait]
impl ProbeSender for NetProbeSender<'_> {
    async fn send(&mut self, body: Vec<u8>) -> Result<ProbeResponse, ProviderError> {
        let headers: Vec<(&str, &str)> = self
            .headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.expose()))
            .collect();
        let response = self
            .net
            .post_json_with_headers(&self.host, &body, &headers)
            .await?;
        read_probe_response(response).await
    }
}

async fn read_probe_response(response: Response) -> Result<ProbeResponse, ProviderError> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_PROBE_RESPONSE_BYTES as u64)
    {
        return Err(ProviderError::BadResponse(
            "provider probe response exceeded its size limit".into(),
        ));
    }
    let status = response.status();
    let headers = response.headers().clone();
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(hamnava_net::NetError::from)?;
        if body
            .len()
            .checked_add(chunk.len())
            .map_or(true, |length| length > MAX_PROBE_RESPONSE_BYTES)
        {
            return Err(ProviderError::BadResponse(
                "provider probe response exceeded its size limit".into(),
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(ProbeResponse {
        status,
        headers,
        body,
    })
}

async fn run_probe<S: ProbeSender>(
    source: &ModelCatalogSource,
    model: &str,
    jpeg: &[u8],
    sender: &mut S,
) -> Result<(), VisionProbeError> {
    let mut options = ProbeOptions::new(source);
    let mut token_parameter_retried = false;
    for _ in 0..MAX_PROBE_ATTEMPTS {
        let request = build_probe_request(source, model, jpeg, &options);
        let body = serde_json::to_vec(&request).map_err(|_| {
            VisionProbeError::Unverified(ProviderError::BadResponse(
                "could not encode the provider probe".into(),
            ))
        })?;
        let response = sender
            .send(body)
            .await
            .map_err(VisionProbeError::Unverified)?;
        if response.status.is_success() {
            let value: Value = serde_json::from_slice(&response.body).map_err(|_| {
                VisionProbeError::Unverified(ProviderError::BadResponse(
                    "provider returned an invalid probe response".into(),
                ))
            })?;
            if is_structured_refusal(source, &value) {
                return Err(VisionProbeError::Unverified(ProviderError::Refused(
                    "provider refused the image probe".into(),
                )));
            }
            if has_completion(source, &value) {
                return Ok(());
            }
            if output_was_truncated(source, &value) {
                if options.output_tokens < MAX_OUTPUT_TOKENS {
                    options.output_tokens = MAX_OUTPUT_TOKENS;
                    continue;
                }
                return Err(VisionProbeError::OutputLimit);
            }
            return Err(VisionProbeError::IncompleteResponse);
        }
        if !token_parameter_retried
            && matches!(source, ModelCatalogSource::OpenAiCompat { .. })
            && is_parameter_rejection(response.status, &response.body, options.token_parameter)
        {
            options.token_parameter = if options.token_parameter == "max_tokens" {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            token_parameter_retried = true;
            continue;
        }
        if options.reasoning_control
            && is_reasoning_control_rejection(response.status, &response.body)
        {
            options.reasoning_control = false;
            continue;
        }
        return Err(classify_failure(&response));
    }
    Err(VisionProbeError::Unverified(ProviderError::BadResponse(
        "provider rejected the probe request".into(),
    )))
}

struct ProbeOptions {
    reasoning_control: bool,
    token_parameter: &'static str,
    output_tokens: u32,
}

impl ProbeOptions {
    fn new(source: &ModelCatalogSource) -> Self {
        let official_openai = matches!(source,
            ModelCatalogSource::OpenAiCompat { base_url }
                if Url::parse(base_url).is_ok_and(|url| url.host_str() == Some("api.openai.com"))
        );
        Self {
            reasoning_control: true,
            token_parameter: if official_openai {
                "max_completion_tokens"
            } else {
                "max_tokens"
            },
            output_tokens: INITIAL_OUTPUT_TOKENS,
        }
    }
}

fn build_probe_request(
    source: &ModelCatalogSource,
    model: &str,
    jpeg: &[u8],
    options: &ProbeOptions,
) -> Value {
    let image = STANDARD.encode(jpeg);
    match source {
        ModelCatalogSource::Ollama { .. } => {
            let mut request = json!({
                "model": model,
                "messages": [{"role":"user","content":PROBE_INSTRUCTION,"images":[image]}],
                "stream": false,
                "options": {"num_predict": options.output_tokens}
            });
            if options.reasoning_control {
                request["think"] = json!(false);
            }
            request
        }
        ModelCatalogSource::Anthropic => {
            let mut request = json!({
                "model": model,
                "max_tokens": options.output_tokens,
                "stream": false,
                "messages": [{"role":"user","content":[
                    {"type":"text","text":PROBE_INSTRUCTION},
                    {"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":image}}
                ]}]
            });
            if options.reasoning_control {
                request["thinking"] = json!({"type":"disabled"});
            }
            request
        }
        ModelCatalogSource::OpenAiCompat { .. } => {
            let mut request = json!({
                "model": model,
                "messages": [{"role":"user","content":[
                    {"type":"text","text":PROBE_INSTRUCTION},
                    {"type":"image_url","image_url":{"url":format!("data:image/jpeg;base64,{image}")}}
                ]}],
                "stream": false
            });
            request[options.token_parameter] = json!(options.output_tokens);
            if options.reasoning_control {
                request["reasoning_effort"] = json!("none");
            }
            request
        }
        ModelCatalogSource::Gemini { .. } => {
            let mut request = json!({
                "model": model,
                "input": [
                    {"type":"text","text":PROBE_INSTRUCTION},
                    {"type":"image","data":image,"mime_type":"image/jpeg"}
                ],
                "generation_config": {"max_output_tokens": options.output_tokens},
                "stream": false,
                "store": false
            });
            if options.reasoning_control {
                request["generation_config"]["thinking_config"] = json!({"thinking_budget": 0});
            }
            request
        }
        ModelCatalogSource::Zai { .. } => {
            let mut request = json!({
                "model": model,
                "messages": [{"role":"user","content":[
                    {"type":"text","text":PROBE_INSTRUCTION},
                    {"type":"image_url","image_url":{"url":format!("data:image/jpeg;base64,{image}")}}
                ]}],
                "max_tokens": options.output_tokens,
                "stream": false
            });
            if options.reasoning_control {
                request["thinking"] = json!({"type":"disabled"});
            }
            request
        }
    }
}

fn has_completion(source: &ModelCatalogSource, value: &Value) -> bool {
    match source {
        ModelCatalogSource::Ollama { .. } => value["message"]["content"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty()),
        ModelCatalogSource::Anthropic => value["content"].as_array().is_some_and(|blocks| {
            blocks.iter().any(|block| {
                block["type"] == "text"
                    && block["text"]
                        .as_str()
                        .is_some_and(|text| !text.trim().is_empty())
            })
        }),
        ModelCatalogSource::OpenAiCompat { .. } | ModelCatalogSource::Zai { .. } => value
            ["choices"]
            .as_array()
            .and_then(|choices| choices.first())
            .is_some_and(|choice| {
                choice["message"]["content"]
                    .as_str()
                    .is_some_and(|text| !text.trim().is_empty())
                    || choice["message"]["content"]
                        .as_array()
                        .is_some_and(|parts| {
                            parts.iter().any(|part| {
                                part["text"]
                                    .as_str()
                                    .is_some_and(|text| !text.trim().is_empty())
                            })
                        })
            }),
        ModelCatalogSource::Gemini { .. } => {
            value["status"] == "completed"
                && value["steps"].as_array().is_some_and(|steps| {
                    steps.iter().any(|step| {
                        step["type"] == "model_output"
                            && step["content"].as_array().is_some_and(|parts| {
                                parts.iter().any(|part| {
                                    part["type"] == "text"
                                        && part["text"]
                                            .as_str()
                                            .is_some_and(|text| !text.trim().is_empty())
                                })
                            })
                    })
                })
        }
    }
}

fn is_structured_refusal(source: &ModelCatalogSource, value: &Value) -> bool {
    match source {
        ModelCatalogSource::Ollama { .. } => false,
        ModelCatalogSource::Anthropic => {
            value["stop_reason"] == "refusal"
                || value["content"]
                    .as_array()
                    .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "refusal"))
        }
        ModelCatalogSource::OpenAiCompat { .. } | ModelCatalogSource::Zai { .. } => value
            ["choices"]
            .as_array()
            .and_then(|choices| choices.first())
            .is_some_and(|choice| {
                choice["finish_reason"] == "content_filter"
                    || choice["message"]["refusal"]
                        .as_str()
                        .is_some_and(|refusal| !refusal.is_empty())
            }),
        ModelCatalogSource::Gemini { .. } => value["steps"].as_array().is_some_and(|steps| {
            steps.iter().any(|step| {
                step["type"] == "model_output"
                    && step["content"]
                        .as_array()
                        .is_some_and(|parts| parts.iter().any(|part| part["type"] == "refusal"))
            })
        }),
    }
}

fn output_was_truncated(source: &ModelCatalogSource, value: &Value) -> bool {
    match source {
        ModelCatalogSource::OpenAiCompat { .. } | ModelCatalogSource::Zai { .. } => value
            ["choices"]
            .as_array()
            .and_then(|choices| choices.first())
            .is_some_and(|choice| choice["finish_reason"] == "length"),
        ModelCatalogSource::Anthropic => value["stop_reason"] == "max_tokens",
        ModelCatalogSource::Ollama { .. } => value["done_reason"] == "length",
        ModelCatalogSource::Gemini { .. } => false,
    }
}

fn is_parameter_rejection(status: StatusCode, body: &[u8], parameter: &str) -> bool {
    if !matches!(
        status,
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
    ) || is_explicit_image_rejection(body)
    {
        return false;
    }
    let Some(message) = response_message(body) else {
        return false;
    };
    let message = message.to_ascii_lowercase();
    message.contains(parameter) && contains_parameter_rejection(&message)
}

fn contains_parameter_rejection(message: &str) -> bool {
    [
        "unsupported",
        "not supported",
        "not recognized",
        "unrecognized",
        "unknown",
        "invalid",
        "not allowed",
        "does not support",
    ]
    .iter()
    .any(|phrase| message.contains(phrase))
}

fn is_reasoning_control_rejection(status: StatusCode, body: &[u8]) -> bool {
    if !matches!(
        status,
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
    ) || is_explicit_image_rejection(body)
    {
        return false;
    }
    let Some(message) = response_message(body) else {
        return false;
    };
    let message = message.to_ascii_lowercase();
    let control = ["reasoning_effort", "thinking", "thinking_budget", "think"]
        .iter()
        .any(|field| message.contains(field));
    control && contains_parameter_rejection(&message)
}

fn is_explicit_image_rejection(body: &[u8]) -> bool {
    let Some(message) = response_message(body) else {
        return false;
    };
    let message = message.to_ascii_lowercase();
    let image = ["image", "vision", "multimodal"]
        .iter()
        .any(|term| message.contains(term));
    let rejection = [
        "unsupported",
        "not supported",
        "does not support",
        "doesn't support",
        "not allowed",
        "text-only",
        "text only",
        "cannot accept",
        "can't accept",
    ]
    .iter()
    .any(|phrase| message.contains(phrase));
    image && rejection
}

fn response_message(body: &[u8]) -> Option<String> {
    fn collect(value: &Value, output: &mut Vec<String>) {
        match value {
            Value::String(text) => output.push(text.clone()),
            Value::Array(values) => values.iter().for_each(|value| collect(value, output)),
            Value::Object(values) => values.values().for_each(|value| collect(value, output)),
            _ => {}
        }
    }
    let value: Value = serde_json::from_slice(body).ok()?;
    let mut messages = Vec::new();
    collect(&value, &mut messages);
    (!messages.is_empty()).then(|| messages.join(" "))
}

fn classify_failure(response: &ProbeResponse) -> VisionProbeError {
    let status = response.status;
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        return VisionProbeError::Unverified(ProviderError::Auth(
            "provider rejected the probe credential".into(),
        ));
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        let retry_after = response
            .headers
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(1)
            .min(3600);
        return VisionProbeError::Unverified(ProviderError::RateLimit {
            retry_after: Duration::from_secs(retry_after),
        });
    }
    if status.is_client_error() && is_explicit_image_rejection(&response.body) {
        return VisionProbeError::ImageUnsupported;
    }
    if status.is_server_error() {
        return VisionProbeError::Unverified(ProviderError::Network(
            "provider returned a server error during the image probe".into(),
        ));
    }
    VisionProbeError::RequestRejected {
        status: status.as_u16(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::time::Duration;

    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use proptest::prelude::*;
    use reqwest::{header::HeaderMap, StatusCode};
    use serde_json::Value;

    use super::{
        run_probe, synthetic_jpeg, ModelCatalogSource, ProbeResponse, ProbeSender, VisionProbeError,
    };
    use crate::{CustomApiConfig, ProviderError};

    struct FixtureSender {
        responses: VecDeque<Result<ProbeResponse, ProviderError>>,
        requests: Vec<Value>,
    }

    impl FixtureSender {
        fn new(responses: impl IntoIterator<Item = Result<ProbeResponse, ProviderError>>) -> Self {
            Self {
                responses: responses.into_iter().collect(),
                requests: Vec::new(),
            }
        }
    }

    #[async_trait::async_trait]
    impl ProbeSender for FixtureSender {
        async fn send(&mut self, body: Vec<u8>) -> Result<ProbeResponse, ProviderError> {
            self.requests
                .push(serde_json::from_slice(&body).expect("probe request is JSON"));
            self.responses.pop_front().expect("fixture response exists")
        }
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "Fixture successes share the sender result type with transport-error cases."
    )]
    fn response(status: StatusCode, body: &str) -> Result<ProbeResponse, ProviderError> {
        Ok(ProbeResponse {
            status,
            headers: HeaderMap::new(),
            body: body.as_bytes().to_vec(),
        })
    }

    fn successful_body(source: &ModelCatalogSource) -> &'static str {
        match source {
            ModelCatalogSource::Ollama { .. } => r#"{"message":{"content":"1"},"done":true}"#,
            ModelCatalogSource::Anthropic => {
                r#"{"content":[{"type":"text","text":"1"}],"stop_reason":"end_turn"}"#
            }
            ModelCatalogSource::OpenAiCompat { .. } | ModelCatalogSource::Zai { .. } => {
                r#"{"choices":[{"message":{"content":"1"},"finish_reason":"stop"}]}"#
            }
            ModelCatalogSource::Gemini { .. } => {
                r#"{"status":"completed","steps":[{"type":"model_output","content":[{"type":"text","text":"1"}]}]}"#
            }
        }
    }

    fn image_base64(source: &ModelCatalogSource, request: &Value) -> String {
        match source {
            ModelCatalogSource::Ollama { .. } => request["messages"][0]["images"][0]
                .as_str()
                .expect("Ollama image is base64")
                .to_owned(),
            ModelCatalogSource::Anthropic => request["messages"][0]["content"]
                .as_array()
                .and_then(|blocks| blocks.iter().find(|block| block["type"] == "image"))
                .and_then(|block| block["source"]["data"].as_str())
                .expect("Anthropic image is base64")
                .to_owned(),
            ModelCatalogSource::OpenAiCompat { .. } | ModelCatalogSource::Zai { .. } => request
                ["messages"][0]["content"]
                .as_array()
                .and_then(|parts| parts.iter().find(|part| part["type"] == "image_url"))
                .and_then(|part| part["image_url"]["url"].as_str())
                .and_then(|url| url.strip_prefix("data:image/jpeg;base64,"))
                .expect("OpenAI-compatible image is a JPEG data URL")
                .to_owned(),
            ModelCatalogSource::Gemini { .. } => request["input"]
                .as_array()
                .and_then(|parts| parts.iter().find(|part| part["type"] == "image"))
                .and_then(|part| part["data"].as_str())
                .expect("Gemini image is base64")
                .to_owned(),
        }
    }

    fn sources() -> Vec<(ModelCatalogSource, &'static str)> {
        vec![
            (
                ModelCatalogSource::Ollama {
                    endpoint: "http://127.0.0.1:11434".into(),
                },
                "ollama",
            ),
            (ModelCatalogSource::Anthropic, "anthropic"),
            (
                ModelCatalogSource::OpenAiCompat {
                    base_url: "https://openrouter.ai/api/v1".into(),
                },
                "openai",
            ),
            (
                ModelCatalogSource::Gemini {
                    config: CustomApiConfig::gemini(),
                },
                "gemini",
            ),
            (
                ModelCatalogSource::Zai {
                    config: CustomApiConfig::zai(),
                },
                "zai",
            ),
        ]
    }

    #[tokio::test]
    async fn probe_sends_a_valid_32_pixel_jpeg_and_bounded_output_for_each_provider() {
        for (source, adapter) in sources() {
            let body = successful_body(&source);
            let mut sender = FixtureSender::new([response(StatusCode::OK, body)]);
            let jpeg = synthetic_jpeg().expect("synthetic JPEG encodes");

            run_probe(&source, "exact-model-id", &jpeg, &mut sender)
                .await
                .expect("valid synthetic image is accepted");

            assert_eq!(sender.requests.len(), 1);
            let request = &sender.requests[0];
            assert_eq!(request["model"], "exact-model-id");
            assert!(request.to_string().contains("Describe"));
            let decoded = STANDARD
                .decode(image_base64(&source, request))
                .expect("image payload is valid base64");
            assert!(decoded.starts_with(&[0xff, 0xd8]));
            assert!(decoded.ends_with(&[0xff, 0xd9]));
            let image = image::load_from_memory(&decoded).expect("image payload is a valid JPEG");
            assert_eq!((image.width(), image.height()), (32, 32));

            match adapter {
                "ollama" => {
                    assert_eq!(request["stream"], false);
                    assert_eq!(request["options"]["num_predict"], 256);
                    assert_eq!(request["think"], false);
                }
                "anthropic" | "zai" => {
                    assert_eq!(request["max_tokens"], 256);
                    assert_eq!(request["thinking"]["type"], "disabled");
                }
                "openai" => {
                    assert_eq!(request["max_tokens"], 256);
                    assert_eq!(request["reasoning_effort"], "none");
                }
                "gemini" => {
                    assert_eq!(request["generation_config"]["max_output_tokens"], 256);
                    assert_eq!(
                        request["generation_config"]["thinking_config"]["thinking_budget"],
                        0
                    );
                }
                _ => unreachable!("known fixture adapter"),
            }
        }
    }

    #[tokio::test]
    async fn reasoning_control_rejection_retries_once_without_the_control() {
        let source = ModelCatalogSource::OpenAiCompat {
            base_url: "https://openrouter.ai/api/v1".into(),
        };
        let mut sender = FixtureSender::new([
            response(
                StatusCode::BAD_REQUEST,
                r#"{"error":{"message":"reasoning_effort is not supported"}}"#,
            ),
            response(StatusCode::OK, successful_body(&source)),
        ]);
        let jpeg = synthetic_jpeg().expect("synthetic JPEG encodes");

        run_probe(&source, "model", &jpeg, &mut sender)
            .await
            .expect("one fallback without reasoning control succeeds");

        assert_eq!(sender.requests.len(), 2);
        assert_eq!(sender.requests[0]["reasoning_effort"], "none");
        assert!(sender.requests[1].get("reasoning_effort").is_none());
    }

    #[tokio::test]
    async fn official_openai_probe_uses_completion_tokens_for_gpt_5_1() {
        let source = ModelCatalogSource::OpenAiCompat {
            base_url: "https://api.openai.com/v1".into(),
        };
        let mut sender = FixtureSender::new([response(StatusCode::OK, successful_body(&source))]);
        run_probe(&source, "gpt-5.1", &synthetic_jpeg().unwrap(), &mut sender)
            .await
            .unwrap();
        let request = &sender.requests[0];
        assert!(request.get("max_tokens").is_none());
        let budget = request["max_completion_tokens"].as_u64().unwrap();
        assert!((128..=1024).contains(&budget));
    }

    #[tokio::test]
    async fn compatible_probe_negotiates_token_parameter_after_reasoning_rejection() {
        let source = ModelCatalogSource::OpenAiCompat {
            base_url: "https://gateway.example/v1".into(),
        };
        let mut sender = FixtureSender::new([
            response(
                StatusCode::BAD_REQUEST,
                r#"{"error":{"message":"Unsupported value: reasoning_effort does not support none"}}"#,
            ),
            response(
                StatusCode::BAD_REQUEST,
                r#"{"error":{"param":"max_tokens","message":"Unsupported parameter: max_tokens. Use max_completion_tokens instead."}}"#,
            ),
            response(StatusCode::OK, successful_body(&source)),
        ]);
        run_probe(&source, "gpt-5.1", &synthetic_jpeg().unwrap(), &mut sender)
            .await
            .expect("independent compatibility fallbacks compose");
        assert_eq!(sender.requests.len(), 3);
        assert!(sender.requests[0].get("max_tokens").is_some());
        assert!(sender.requests[2].get("max_tokens").is_none());
        assert!(sender.requests[2].get("max_completion_tokens").is_some());
        assert!(sender.requests[2].get("reasoning_effort").is_none());
    }

    #[tokio::test]
    async fn compatible_probe_can_fall_back_to_legacy_token_parameter() {
        let source = ModelCatalogSource::OpenAiCompat {
            base_url: "https://api.openai.com/v1".into(),
        };
        let mut sender = FixtureSender::new([
            response(
                StatusCode::BAD_REQUEST,
                r#"{"error":{"param":"max_completion_tokens","message":"Unknown parameter: max_completion_tokens"}}"#,
            ),
            response(StatusCode::OK, successful_body(&source)),
        ]);
        run_probe(
            &source,
            "legacy-model",
            &synthetic_jpeg().unwrap(),
            &mut sender,
        )
        .await
        .unwrap();
        assert!(sender.requests[1].get("max_completion_tokens").is_none());
        assert!(sender.requests[1]["max_tokens"].as_u64().unwrap() >= 128);
    }

    #[tokio::test]
    async fn truncated_empty_output_gets_one_bounded_budget_retry() {
        let source = ModelCatalogSource::OpenAiCompat {
            base_url: "https://api.openai.com/v1".into(),
        };
        let mut sender = FixtureSender::new([
            response(
                StatusCode::OK,
                r#"{"choices":[{"message":{"content":" "},"finish_reason":"length"}]}"#,
            ),
            response(StatusCode::OK, successful_body(&source)),
        ]);
        run_probe(&source, "gpt-5.1", &synthetic_jpeg().unwrap(), &mut sender)
            .await
            .expect("truncation is not an image capability rejection");
        assert_eq!(sender.requests.len(), 2);
        let first = sender.requests[0]["max_completion_tokens"]
            .as_u64()
            .unwrap();
        let second = sender.requests[1]["max_completion_tokens"]
            .as_u64()
            .unwrap();
        assert!(second > first && second <= 1024);
    }

    #[tokio::test]
    async fn output_budget_retry_is_bounded_and_diagnostic() {
        let source = ModelCatalogSource::OpenAiCompat {
            base_url: "https://api.openai.com/v1".into(),
        };
        let truncated = r#"{"choices":[{"message":{"content":null},"finish_reason":"length"}]}"#;
        let mut sender = FixtureSender::new([
            response(StatusCode::OK, truncated),
            response(StatusCode::OK, truncated),
        ]);
        let error = run_probe(&source, "gpt-5.1", &synthetic_jpeg().unwrap(), &mut sender)
            .await
            .unwrap_err();
        assert_eq!(sender.requests.len(), 2);
        assert!(error.to_string().contains("output limit"));
    }

    #[tokio::test]
    async fn request_rejection_keeps_http_status_but_never_provider_body() {
        let source = ModelCatalogSource::OpenAiCompat {
            base_url: "https://api.openai.com/v1".into(),
        };
        let mut sender = FixtureSender::new([response(
            StatusCode::NOT_FOUND,
            r#"{"error":{"message":"private-provider-marker"}}"#,
        )]);
        let error = run_probe(&source, "gpt-5.1", &synthetic_jpeg().unwrap(), &mut sender)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("404"));
        assert!(!error.to_string().contains("private-provider-marker"));
    }

    #[tokio::test]
    async fn rejected_fallback_is_not_retried_again() {
        let source = ModelCatalogSource::Anthropic;
        let mut sender = FixtureSender::new([
            response(
                StatusCode::BAD_REQUEST,
                r#"{"error":{"message":"thinking control is unsupported"}}"#,
            ),
            response(
                StatusCode::BAD_REQUEST,
                r#"{"error":{"message":"invalid request"}}"#,
            ),
        ]);
        let jpeg = synthetic_jpeg().expect("synthetic JPEG encodes");

        let result = run_probe(&source, "model", &jpeg, &mut sender).await;

        assert!(matches!(
            result,
            Err(VisionProbeError::RequestRejected { status: 400 })
        ));
        assert_eq!(sender.requests.len(), 2);
        assert!(sender.requests[1].get("thinking").is_none());
    }

    #[tokio::test]
    async fn explicit_image_rejection_is_the_only_unsupported_outcome() {
        let source = ModelCatalogSource::Ollama {
            endpoint: "http://127.0.0.1:11434".into(),
        };
        let mut sender = FixtureSender::new([response(
            StatusCode::BAD_REQUEST,
            r#"{"error":"model does not support image input"}"#,
        )]);
        let jpeg = synthetic_jpeg().expect("synthetic JPEG encodes");

        let result = run_probe(&source, "text-model", &jpeg, &mut sender).await;

        assert!(matches!(result, Err(VisionProbeError::ImageUnsupported)));
    }

    #[tokio::test]
    async fn auth_rate_limit_and_transport_failures_remain_unverified() {
        let source = ModelCatalogSource::Ollama {
            endpoint: "http://127.0.0.1:11434".into(),
        };
        let jpeg = synthetic_jpeg().expect("synthetic JPEG encodes");

        let mut auth = FixtureSender::new([response(
            StatusCode::UNAUTHORIZED,
            r#"{"error":"key must not appear in errors"}"#,
        )]);
        assert!(matches!(
            run_probe(&source, "model", &jpeg, &mut auth).await,
            Err(VisionProbeError::Unverified(ProviderError::Auth(_)))
        ));

        let mut quota = FixtureSender::new([response(
            StatusCode::TOO_MANY_REQUESTS,
            r#"{"error":"quota"}"#,
        )]);
        assert!(matches!(
            run_probe(&source, "model", &jpeg, &mut quota).await,
            Err(VisionProbeError::Unverified(ProviderError::RateLimit { retry_after }))
                if retry_after == Duration::from_secs(1)
        ));

        let mut network = FixtureSender::new([Err(ProviderError::Network("offline".into()))]);
        assert!(matches!(
            run_probe(&source, "model", &jpeg, &mut network).await,
            Err(VisionProbeError::Unverified(ProviderError::Network(_)))
        ));
    }

    #[tokio::test]
    async fn a_structured_provider_refusal_is_unverified_not_positive() {
        let source = ModelCatalogSource::OpenAiCompat {
            base_url: "https://openrouter.ai/api/v1".into(),
        };
        let mut sender = FixtureSender::new([response(
            StatusCode::OK,
            r#"{"choices":[{"message":{"content":"I cannot inspect this image.","refusal":"image refusal"},"finish_reason":"stop"}]}"#,
        )]);
        let jpeg = synthetic_jpeg().expect("synthetic JPEG encodes");

        assert!(matches!(
            run_probe(&source, "model", &jpeg, &mut sender).await,
            Err(VisionProbeError::Unverified(ProviderError::Refused(_)))
        ));
    }

    #[tokio::test]
    async fn repeated_token_parameter_rejections_do_not_loop() {
        let source = ModelCatalogSource::OpenAiCompat {
            base_url: "https://api.openai.com/v1".into(),
        };
        let mut sender = FixtureSender::new([
            response(
                StatusCode::BAD_REQUEST,
                r#"{"error":{"message":"Unknown parameter max_completion_tokens"}}"#,
            ),
            response(
                StatusCode::BAD_REQUEST,
                r#"{"error":{"message":"Unknown parameter max_tokens"}}"#,
            ),
        ]);
        let result = run_probe(&source, "model", &synthetic_jpeg().unwrap(), &mut sender).await;
        assert!(matches!(
            result,
            Err(VisionProbeError::RequestRejected { status: 400 })
        ));
        assert_eq!(sender.requests.len(), 2);
    }

    #[tokio::test]
    async fn empty_untruncated_success_is_not_verified_or_retried() {
        let source = ModelCatalogSource::OpenAiCompat {
            base_url: "https://api.openai.com/v1".into(),
        };
        let mut sender = FixtureSender::new([response(
            StatusCode::OK,
            r#"{"choices":[{"message":{"content":" "},"finish_reason":"stop"}]}"#,
        )]);
        let result = run_probe(&source, "model", &synthetic_jpeg().unwrap(), &mut sender).await;
        assert!(matches!(result, Err(VisionProbeError::IncompleteResponse)));
        assert_eq!(sender.requests.len(), 1);
    }

    proptest! {
        #[test]
        fn retry_classifiers_ignore_non_validation_statuses(
            message in ".{0,256}",
            status in 100_u16..600,
        ) {
            prop_assume!(status != 400 && status != 422);
            let body = serde_json::to_vec(&serde_json::json!({
                "error": {"message": format!("unsupported max_tokens reasoning_effort {message}")}
            })).unwrap();
            let status = StatusCode::from_u16(status).unwrap();
            prop_assert!(!super::is_parameter_rejection(status, &body, "max_tokens"));
            prop_assert!(!super::is_reasoning_control_rejection(status, &body));
        }
    }

    #[tokio::test]
    async fn malformed_success_response_is_unverified_not_unsupported() {
        let source = ModelCatalogSource::Ollama {
            endpoint: "http://127.0.0.1:11434".into(),
        };
        let mut sender = FixtureSender::new([response(StatusCode::OK, "not-json")]);
        let jpeg = synthetic_jpeg().expect("synthetic JPEG encodes");

        assert!(matches!(
            run_probe(&source, "model", &jpeg, &mut sender).await,
            Err(VisionProbeError::Unverified(ProviderError::BadResponse(_)))
        ));
    }
}
