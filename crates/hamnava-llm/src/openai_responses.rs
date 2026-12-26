//! `OpenAI`'s Responses API (`/v1/responses`).
//!
//! `OpenAI` itself always gets this API. Compatible servers get it only when
//! their chat-completions endpoint refuses a tool request and names it.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use eventsource_stream::Eventsource;
use futures_core::stream::BoxStream;
use futures_util::StreamExt;
use serde::Serialize;

use crate::error::ProviderError;
use crate::types::{ChatEvent, ChatRequest, StopReason, Usage};

#[derive(Serialize)]
pub struct Request {
    model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    instructions: String,
    input: Vec<InputMessage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<FunctionTool>,
    stream: bool,
    /// Nothing here needs a server-side conversation; don't keep one.
    store: bool,
    max_output_tokens: u32,
    /// Low effort on tool requests keeps reasoning inside a small plan
    /// budget; plain chat keeps the model default. Dropped on
    /// retry if the model refuses it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<Reasoning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<&'static str>,
}

#[derive(Serialize)]
pub struct Reasoning {
    effort: &'static str,
}

#[derive(Serialize)]
struct InputMessage {
    role: &'static str,
    content: Vec<InputPart>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum InputPart {
    InputText {
        text: String,
    },
    InputImage {
        image_url: String,
        /// "auto" may pick the low-detail path, which can't read screen text.
        detail: &'static str,
    },
}

#[derive(Serialize)]
struct FunctionTool {
    #[serde(rename = "type")]
    kind: &'static str,
    name: String,
    description: String,
    parameters: serde_json::Value,
    /// Tool schemas here are not written for strict mode's restrictions.
    strict: bool,
}

impl Request {
    /// Asks for `effort` instead of the default, with room for the thinking.
    pub const fn think(&mut self, effort: &'static str) {
        self.reasoning = Some(Reasoning { effort });
        self.max_output_tokens = self
            .max_output_tokens
            .saturating_add(crate::openai_compat::thinking_headroom(effort));
    }
}

/// Builds a streaming Responses request carrying the same content as the
/// chat-completions request would.
pub fn build_request(model: &str, req: &ChatRequest) -> Request {
    let mut text = String::new();
    if let Some(memory) = &req.memory_context {
        text.push_str(memory);
        text.push('\n');
    }
    text.push_str(&req.user_turn);
    let mut content = vec![InputPart::InputText { text }];
    if let Some(image) = &req.image {
        content.push(InputPart::InputImage {
            image_url: format!(
                "data:image/jpeg;base64,{}",
                STANDARD.encode(&image.jpeg_bytes)
            ),
            detail: "high",
        });
    }
    let tools = req
        .tool_schema
        .iter()
        .flatten()
        .map(|def| FunctionTool {
            kind: "function",
            name: def.name.clone(),
            description: def.description.clone(),
            parameters: def.input_schema.clone(),
            strict: false,
        })
        .collect();
    Request {
        model: model.to_string(),
        instructions: req.system_prompt.clone(),
        input: vec![InputMessage {
            role: "user",
            content,
        }],
        tools,
        stream: true,
        store: false,
        max_output_tokens: req.max_tokens,
        reasoning: req
            .tool_schema
            .is_some()
            .then_some(Reasoning { effort: "low" }),
        service_tier: None,
    }
}

/// True when chat completions refused this request and named the Responses
/// API as the way to send it.
pub fn asks_for_responses_api(status: reqwest::StatusCode, body: &str) -> bool {
    status == reqwest::StatusCode::BAD_REQUEST
        && serde_json::from_str::<serde_json::Value>(body).is_ok_and(|value| {
            value["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains("/v1/responses"))
        })
}

fn function_call(item: &serde_json::Value) -> Result<ChatEvent, ProviderError> {
    let arguments = item["arguments"].as_str().unwrap_or_default();
    let input = if arguments.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(arguments).map_err(|err| {
            ProviderError::BadResponse(format!("function_call JSON decode: {err}"))
        })?
    };
    Ok(ChatEvent::ToolCall {
        id: item["call_id"].as_str().unwrap_or_default().to_string(),
        name: item["name"].as_str().unwrap_or_default().to_string(),
        input,
    })
}

fn usage(response: &serde_json::Value) -> Option<Usage> {
    let usage = &response["usage"];
    let read = |field: &str| {
        usage[field]
            .as_u64()
            .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
    };
    let usage = Usage {
        input_tokens: read("input_tokens"),
        output_tokens: read("output_tokens"),
    };
    (usage.input_tokens > 0 || usage.output_tokens > 0).then_some(usage)
}

fn incomplete_reason(response: &serde_json::Value) -> StopReason {
    match response["incomplete_details"]["reason"].as_str() {
        Some("max_output_tokens") => StopReason::MaxTokens,
        Some("content_filter") => StopReason::ContentFiltered,
        Some(other) => StopReason::Other(other.to_string()),
        None => StopReason::Other("incomplete".into()),
    }
}

fn failure_message(event: &serde_json::Value) -> String {
    event["response"]["error"]["message"]
        .as_str()
        .or_else(|| event["message"].as_str())
        .unwrap_or("the response failed")
        .to_string()
}

/// Decodes a Responses SSE byte stream into `ChatEvent`s. Each function call
/// is emitted as soon as its item is done, so a plan's first action can run
/// while the rest stream in.
pub fn sse_events(
    byte_stream: impl futures_core::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
) -> BoxStream<'static, Result<ChatEvent, ProviderError>> {
    let stream = async_stream::try_stream! {
        let es = byte_stream.eventsource();
        futures_util::pin_mut!(es);
        yield ChatEvent::Started { message_id: uuid::Uuid::new_v4().to_string() };
        let mut emitted_calls = false;

        while let Some(frame) = es.next().await {
            let frame = frame.map_err(|err| ProviderError::BadResponse(format!("SSE decode: {err}")))?;
            if frame.data.trim() == "[DONE]" {
                break;
            }
            let event: serde_json::Value = serde_json::from_str(&frame.data)
                .map_err(|err| ProviderError::BadResponse(format!("event decode: {err}")))?;
            match event["type"].as_str().unwrap_or_default() {
                "response.output_text.delta" => {
                    if let Some(text) = event["delta"].as_str().filter(|t| !t.is_empty()) {
                        yield ChatEvent::TextDelta { text: text.to_string() };
                    }
                }
                "response.output_item.done" if event["item"]["type"] == "function_call" => {
                    emitted_calls = true;
                    yield function_call(&event["item"])?;
                }
                kind @ ("response.completed" | "response.incomplete") => {
                    let response = &event["response"];
                    if let Some(usage) = usage(response) {
                        yield ChatEvent::Usage(usage);
                    }
                    let stop_reason = if emitted_calls {
                        StopReason::ToolUse
                    } else if kind == "response.incomplete" {
                        incomplete_reason(response)
                    } else {
                        StopReason::EndTurn
                    };
                    yield ChatEvent::Done { stop_reason };
                    return;
                }
                "response.failed" | "error" => {
                    Err(ProviderError::BadResponse(failure_message(&event)))?;
                }
                _ => {}
            }
        }
        // Ended without a terminal event: still a completion, as on chat completions.
        let stop_reason = if emitted_calls { StopReason::ToolUse } else { StopReason::EndTurn };
        yield ChatEvent::Done { stop_reason };
    };
    Box::pin(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ToolDef;

    fn request() -> ChatRequest {
        ChatRequest {
            system_prompt: "you are hamnava".into(),
            memory_context: Some("memory".into()),
            user_turn: "click it".into(),
            image: None,
            tool_schema: Some(vec![ToolDef {
                name: "observe".into(),
                description: "look".into(),
                input_schema: serde_json::json!({"type": "object"}),
            }]),
            max_tokens: 4096,
        }
    }

    async fn events(body: &'static str) -> Vec<Result<ChatEvent, ProviderError>> {
        let chunks =
            futures_util::stream::iter([Ok::<_, reqwest::Error>(bytes::Bytes::from(body))]);
        sse_events(chunks).collect().await
    }

    #[test]
    fn request_carries_instructions_input_and_flat_function_tools() {
        let body = serde_json::to_value(build_request("gpt-6.2-sol", &request())).unwrap();
        assert_eq!(body["instructions"], "you are hamnava");
        assert_eq!(body["input"][0]["role"], "user");
        assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
        assert_eq!(body["input"][0]["content"][0]["text"], "memory\nclick it");
        assert_eq!(body["tools"][0]["type"], "function");
        assert_eq!(body["tools"][0]["name"], "observe");
        assert_eq!(body["tools"][0]["strict"], false);
        assert_eq!(body["max_output_tokens"], 4096);
        assert_eq!(body["reasoning"]["effort"], "low");
        assert_eq!(body["store"], false);
        assert!(body.get("service_tier").is_none());
        let mut chat = request();
        chat.tool_schema = None;
        let body = serde_json::to_value(build_request("gpt-6.2-sol", &chat)).unwrap();
        assert!(body.get("tools").is_none());
        assert!(body.get("reasoning").is_none());
    }

    #[test]
    fn a_chosen_thinking_level_replaces_the_default_for_chat_and_tools() {
        let mut chat = request();
        chat.tool_schema = None;
        for req in [request(), chat] {
            for (effort, limit) in [("none", 4096), ("high", 20_096)] {
                let mut body = build_request("gpt-6.2-sol", &req);
                body.think(effort);
                let body = serde_json::to_value(body).unwrap();
                assert_eq!(body["reasoning"]["effort"], effort);
                assert_eq!(body["max_output_tokens"], limit);
            }
        }
    }

    #[test]
    fn only_a_400_naming_the_responses_api_asks_for_it() {
        let hint = r#"{"error":{"message":"Function tools with reasoning_effort are not supported for gpt-6.2-sol in /v1/chat/completions. To use function tools, use /v1/responses or set reasoning_effort to 'none'.","type":"invalid_request_error","param":"reasoning_effort","code":null}}"#;
        assert!(asks_for_responses_api(
            reqwest::StatusCode::BAD_REQUEST,
            hint
        ));
        assert!(!asks_for_responses_api(
            reqwest::StatusCode::UNAUTHORIZED,
            hint
        ));
        assert!(!asks_for_responses_api(
            reqwest::StatusCode::BAD_REQUEST,
            r#"{"error":{"message":"max_tokens is not supported"}}"#
        ));
        assert!(!asks_for_responses_api(
            reqwest::StatusCode::BAD_REQUEST,
            "not json"
        ));
    }

    #[tokio::test]
    async fn stream_yields_text_calls_usage_and_tool_use() {
        let got = events(concat!(
            "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{}}\n\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\n",
            "data: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"reasoning\"}}\n\n",
            "data: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"observe\",\"arguments\":\"{\\\"x\\\":1}\"}}\n\n",
            "data: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call\",\"call_id\":\"call_2\",\"name\":\"observe\",\"arguments\":\"\"}}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":7,\"output_tokens\":3}}}\n\n",
        ))
        .await;
        let got: Vec<ChatEvent> = got.into_iter().map(Result::unwrap).collect();
        assert!(matches!(got[0], ChatEvent::Started { .. }));
        assert!(matches!(&got[1], ChatEvent::TextDelta { text } if text == "ok"));
        assert!(matches!(&got[2], ChatEvent::ToolCall { id, name, input }
            if id == "call_1" && name == "observe" && input["x"] == 1));
        assert!(matches!(&got[3], ChatEvent::ToolCall { id, input, .. }
            if id == "call_2" && *input == serde_json::json!({})));
        assert!(matches!(
            got[4],
            ChatEvent::Usage(Usage {
                input_tokens: 7,
                output_tokens: 3
            })
        ));
        assert!(matches!(
            got[5],
            ChatEvent::Done {
                stop_reason: StopReason::ToolUse
            }
        ));
        assert_eq!(got.len(), 6);
    }

    #[tokio::test]
    async fn incomplete_and_failed_responses_are_reported() {
        let got = events(
            "data: {\"type\":\"response.incomplete\",\"response\":{\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n\n",
        )
        .await;
        assert!(matches!(
            got.last(),
            Some(Ok(ChatEvent::Done {
                stop_reason: StopReason::MaxTokens
            }))
        ));

        let got = events(
            "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"message\":\"boom\"}}}\n\n",
        )
        .await;
        assert!(matches!(got.last(), Some(Err(ProviderError::BadResponse(m))) if m == "boom"));
    }
}
