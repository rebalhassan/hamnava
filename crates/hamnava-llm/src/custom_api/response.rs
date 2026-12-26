//! Complete JSON reply and tool-call normalization, without echoing bodies.

use serde_json::Value;

use super::config::{invalid, CustomApiConfig, CustomApiFormat};
use super::MAX_TOOL_BYTES;
use crate::{ChatEvent, ProviderError, StopReason, Usage};

pub(super) fn arguments(value: &Value) -> Result<Value, ProviderError> {
    let parsed = if let Some(text) = value.as_str() {
        if text.len() > MAX_TOOL_BYTES {
            return Err(invalid("tool arguments are too large"));
        }
        serde_json::from_str(text).map_err(|_| invalid("tool arguments are not valid JSON"))?
    } else {
        value.clone()
    };
    if !parsed.is_object() || parsed.to_string().len() > MAX_TOOL_BYTES {
        return Err(invalid("tool arguments must be a bounded JSON object"));
    }
    Ok(parsed)
}

pub(super) fn tool_call(
    id: &Value,
    name: &Value,
    input: &Value,
) -> Result<ChatEvent, ProviderError> {
    let name = name
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or_else(|| invalid("tool name is missing or invalid"))?;
    let id = id
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 1024)
        .map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_owned);
    Ok(ChatEvent::ToolCall {
        id,
        name: name.to_owned(),
        input: arguments(input)?,
    })
}

pub(super) fn reason(reason: &str) -> StopReason {
    match reason {
        "tool_calls" | "tool_use" | "requires_action" => StopReason::ToolUse,
        "length" | "max_tokens" | "max_output_tokens" => StopReason::MaxTokens,
        "content_filter" | "safety" => StopReason::ContentFiltered,
        _ => StopReason::EndTurn,
    }
}

pub(super) fn usage(
    input: Option<&Value>,
    output: Option<&Value>,
) -> Result<Option<ChatEvent>, ProviderError> {
    let token = |value: Option<&Value>| -> Result<u32, ProviderError> {
        value.filter(|v| !v.is_null()).map_or(Ok(0), |v| {
            v.as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| invalid("invalid token usage"))
        })
    };
    if input.is_none() && output.is_none() {
        return Ok(None);
    }
    Ok(Some(ChatEvent::Usage(Usage {
        input_tokens: token(input)?,
        output_tokens: token(output)?,
    })))
}

pub(super) fn mapped_events(
    config: &CustomApiConfig,
    value: &Value,
) -> Result<Vec<ChatEvent>, ProviderError> {
    let mut events = Vec::new();
    if let Some(text) = value.pointer(&config.text_pointer).filter(|v| !v.is_null()) {
        let text = text
            .as_str()
            .ok_or_else(|| invalid("mapped response text is not a string"))?;
        if !text.is_empty() {
            events.push(ChatEvent::TextDelta {
                text: text.to_owned(),
            });
        }
    }
    if config.tools {
        if let Some(calls) = value
            .pointer(&config.tool_calls_pointer)
            .filter(|v| !v.is_null())
        {
            let calls = calls
                .as_array()
                .ok_or_else(|| invalid("mapped tool calls are not an array"))?;
            if calls.len() > 128 {
                return Err(invalid("too many tool calls"));
            }
            for call in calls {
                events.push(tool_call(
                    call.pointer(&config.tool_id_pointer)
                        .unwrap_or(&Value::Null),
                    call.pointer(&config.tool_name_pointer)
                        .unwrap_or(&Value::Null),
                    call.pointer(&config.tool_arguments_pointer)
                        .unwrap_or(&Value::Null),
                )?);
            }
        }
    }
    let input = (!config.input_tokens_pointer.is_empty())
        .then(|| value.pointer(&config.input_tokens_pointer))
        .flatten();
    let output = (!config.output_tokens_pointer.is_empty())
        .then(|| value.pointer(&config.output_tokens_pointer))
        .flatten();
    if let Some(event) = usage(input, output)? {
        events.push(event);
    }
    Ok(events)
}

// Keeping wire variants together makes the normalization contract auditable.
#[allow(clippy::too_many_lines)]
pub(super) fn decode_json(
    config: &CustomApiConfig,
    value: &Value,
) -> Result<Vec<ChatEvent>, ProviderError> {
    if value.get("error").is_some_and(|v| !v.is_null()) {
        return Err(invalid("provider reported an error"));
    }
    let mut events = Vec::new();
    let stop = match config.format {
        CustomApiFormat::OpenAi => {
            let choice = value
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|v| v.first())
                .ok_or_else(|| invalid("response has no completion choice"))?;
            let message = choice
                .get("message")
                .ok_or_else(|| invalid("response has no assistant message"))?;
            if let Some(text) = message.get("content").and_then(Value::as_str) {
                events.push(ChatEvent::TextDelta { text: text.into() });
            }
            if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
                if !config.tools || calls.len() > 128 {
                    return Err(invalid("unexpected or excessive tool calls"));
                }
                for call in calls {
                    events.push(tool_call(
                        &call["id"],
                        &call["function"]["name"],
                        &call["function"]["arguments"],
                    )?);
                }
            }
            if let Some(event) = usage(
                value.pointer("/usage/prompt_tokens"),
                value.pointer("/usage/completion_tokens"),
            )? {
                events.push(event);
            }
            reason(
                choice
                    .get("finish_reason")
                    .and_then(Value::as_str)
                    .unwrap_or("stop"),
            )
        }
        CustomApiFormat::GeminiInteractions => {
            let steps = value
                .get("steps")
                .and_then(Value::as_array)
                .ok_or_else(|| invalid("response has no interaction steps"))?;
            if steps.len() > 256 {
                return Err(invalid("too many interaction steps"));
            }
            for step in steps {
                match step.get("type").and_then(Value::as_str) {
                    Some("model_output") => {
                        if let Some(content) = step.get("content").and_then(Value::as_array) {
                            for part in content {
                                if part.get("type").and_then(Value::as_str) == Some("text") {
                                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                                        events.push(ChatEvent::TextDelta { text: text.into() });
                                    }
                                }
                            }
                        }
                    }
                    Some("function_call") => {
                        if !config.tools {
                            return Err(invalid("unexpected tool call"));
                        }
                        events.push(tool_call(&step["id"], &step["name"], &step["arguments"])?);
                    }
                    _ => {}
                }
            }
            if let Some(event) = usage(
                value.pointer("/usage/total_input_tokens"),
                value.pointer("/usage/total_output_tokens"),
            )? {
                events.push(event);
            }
            let status = value
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("completed");
            if !matches!(status, "completed" | "requires_action") {
                return Err(invalid("interaction did not complete successfully"));
            }
            reason(status)
        }
        _ => {
            events = mapped_events(config, value)?;
            if events
                .iter()
                .any(|e| matches!(e, ChatEvent::ToolCall { .. }))
            {
                StopReason::ToolUse
            } else {
                StopReason::EndTurn
            }
        }
    };
    if !events
        .iter()
        .any(|e| matches!(e, ChatEvent::TextDelta { .. } | ChatEvent::ToolCall { .. }))
    {
        return Err(invalid(
            "response did not contain mapped text or a tool call",
        ));
    }
    events.push(ChatEvent::Done { stop_reason: stop });
    Ok(events)
}
