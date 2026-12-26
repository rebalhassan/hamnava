//! Bounded incremental SSE/NDJSON framing and native tool accumulation.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::config::{invalid, CustomApiConfig, CustomApiFormat};
use super::response::{arguments, mapped_events, reason, tool_call, usage};
use super::{MAX_FRAME_BYTES, MAX_RESPONSE_BYTES, MAX_TOOL_BYTES};
use crate::{ChatEvent, ProviderError, StopReason};

#[derive(Default)]
struct Step {
    kind: String,
    id: String,
    name: String,
    fragments: String,
    initial: Option<Value>,
}

impl Step {
    fn append(&mut self, fragment: &str) -> Result<(), ProviderError> {
        if self.fragments.len().saturating_add(fragment.len()) > MAX_TOOL_BYTES {
            return Err(invalid("tool argument buffer exceeded its limit"));
        }
        self.fragments.push_str(fragment);
        Ok(())
    }

    fn event(self) -> Result<ChatEvent, ProviderError> {
        let input = if self.fragments.is_empty() {
            self.initial
                .as_ref()
                .map_or_else(|| Ok(json!({})), arguments)?
        } else {
            arguments(&json!(self.fragments))?
        };
        tool_call(&json!(self.id), &json!(self.name), &input)
    }
}

pub(super) struct StreamDecoder {
    config: CustomApiConfig,
    line: Vec<u8>,
    data: String,
    event: String,
    total: usize,
    frame_bytes: usize,
    steps: BTreeMap<u64, Step>,
    done: bool,
    meaningful: bool,
}

impl StreamDecoder {
    pub(super) const fn new(config: CustomApiConfig) -> Self {
        Self {
            config,
            line: Vec::new(),
            data: String::new(),
            event: String::new(),
            total: 0,
            frame_bytes: 0,
            steps: BTreeMap::new(),
            done: false,
            meaningful: false,
        }
    }

    pub(super) fn feed(&mut self, bytes: &[u8]) -> Result<Vec<ChatEvent>, ProviderError> {
        if self.done {
            return Ok(Vec::new());
        }
        self.total = self.total.saturating_add(bytes.len());
        if self.total > MAX_RESPONSE_BYTES {
            return Err(invalid("response exceeded its size limit"));
        }
        let mut events = Vec::new();
        for &byte in bytes {
            self.frame_bytes = self.frame_bytes.saturating_add(1);
            if self.frame_bytes > MAX_FRAME_BYTES {
                return Err(invalid("stream frame exceeded its size limit"));
            }
            if byte == b'\n' {
                let line = std::mem::take(&mut self.line);
                let line = std::str::from_utf8(&line)
                    .map_err(|_| invalid("stream is not UTF-8"))?
                    .trim_end_matches('\r');
                events.extend(self.line(line)?);
                if self.done {
                    break;
                }
            } else {
                self.line.push(byte);
            }
        }
        self.meaningful |= events
            .iter()
            .any(|e| matches!(e, ChatEvent::TextDelta { .. } | ChatEvent::ToolCall { .. }));
        Ok(events)
    }

    fn line(&mut self, line: &str) -> Result<Vec<ChatEvent>, ProviderError> {
        if self.config.format == CustomApiFormat::Ndjson {
            self.frame_bytes = 0;
            if line.trim().is_empty() {
                return Ok(Vec::new());
            }
            return self.frame(line, "");
        }
        if line.is_empty() {
            self.frame_bytes = 0;
            let data = std::mem::take(&mut self.data);
            let event = std::mem::take(&mut self.event);
            if data.is_empty() {
                return Ok(Vec::new());
            }
            return self.frame(data.trim_end_matches('\n'), &event);
        }
        if let Some(data) = line.strip_prefix("data:") {
            self.data.push_str(data.strip_prefix(' ').unwrap_or(data));
            self.data.push('\n');
        } else if let Some(event) = line.strip_prefix("event:") {
            event.trim().clone_into(&mut self.event);
        }
        Ok(Vec::new())
    }

    fn frame(&mut self, data: &str, event: &str) -> Result<Vec<ChatEvent>, ProviderError> {
        if data.trim() == "[DONE]" {
            if !self.meaningful
                || !self.steps.is_empty()
                || self.config.format == CustomApiFormat::GeminiInteractions
            {
                return Err(invalid(
                    "stream ended before completing its tool calls or interaction",
                ));
            }
            self.done = true;
            return Ok(vec![ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            }]);
        }
        let value: Value =
            serde_json::from_str(data).map_err(|_| invalid("stream frame is not valid JSON"))?;
        if value.get("error").is_some_and(|v| !v.is_null()) {
            return Err(invalid("provider reported a streaming error"));
        }
        let events = match self.config.format {
            CustomApiFormat::OpenAi => self.openai(&value),
            CustomApiFormat::GeminiInteractions => {
                let kind = value
                    .get("event_type")
                    .and_then(Value::as_str)
                    .unwrap_or(event);
                self.gemini(&value, kind)
            }
            _ => {
                let mut events = mapped_events(&self.config, &value)?;
                if !self.config.done_pointer.is_empty() {
                    if let Some(done) = value.pointer(&self.config.done_pointer) {
                        if done == &Value::Bool(true)
                            || done.as_str().is_some_and(|s| !s.is_empty())
                        {
                            self.done = true;
                            events.push(ChatEvent::Done {
                                stop_reason: reason(done.as_str().unwrap_or("stop")),
                            });
                        }
                    }
                }
                Ok(events)
            }
        }?;
        self.meaningful |= events.iter().any(|event| {
            matches!(
                event,
                ChatEvent::TextDelta { .. } | ChatEvent::ToolCall { .. }
            )
        });
        if self.done && !self.meaningful {
            return Err(invalid("completed stream contained no mapped reply"));
        }
        Ok(events)
    }

    fn openai(&mut self, value: &Value) -> Result<Vec<ChatEvent>, ProviderError> {
        let mut events = Vec::new();
        if let Some(event) = usage(
            value.pointer("/usage/prompt_tokens"),
            value.pointer("/usage/completion_tokens"),
        )? {
            events.push(event);
        }
        let Some(choice) = value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|v| v.first())
        else {
            return Ok(events);
        };
        if let Some(text) = choice
            .pointer("/delta/content")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            events.push(ChatEvent::TextDelta { text: text.into() });
        }
        if let Some(calls) = choice
            .pointer("/delta/tool_calls")
            .and_then(Value::as_array)
        {
            if !self.config.tools || calls.len() > 128 {
                return Err(invalid("unexpected or excessive tool calls"));
            }
            for (position, call) in calls.iter().enumerate() {
                let index = call
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(position as u64);
                if self.steps.len() >= 128 && !self.steps.contains_key(&index) {
                    return Err(invalid("too many pending tool calls"));
                }
                let step = self.steps.entry(index).or_default();
                if let Some(id) = call.get("id").and_then(Value::as_str) {
                    step.id = id.into();
                }
                if let Some(name) = call.pointer("/function/name").and_then(Value::as_str) {
                    step.name = name.into();
                }
                if let Some(args) = call.pointer("/function/arguments") {
                    if let Some(fragment) = args.as_str() {
                        step.append(fragment)?;
                    } else {
                        step.initial = Some(arguments(args)?);
                    }
                }
            }
        }
        if let Some(stop) = choice
            .get("finish_reason")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            if !self.steps.is_empty() && stop != "tool_calls" {
                return Err(invalid("tool calls did not finish successfully"));
            }
            for (_, step) in std::mem::take(&mut self.steps) {
                events.push(step.event()?);
            }
            self.done = true;
            events.push(ChatEvent::Done {
                stop_reason: reason(stop),
            });
        }
        Ok(events)
    }

    // The step state transitions are kept together for protocol review.
    #[allow(clippy::too_many_lines)]
    fn gemini(&mut self, value: &Value, kind: &str) -> Result<Vec<ChatEvent>, ProviderError> {
        let mut events = Vec::new();
        match kind {
            "step.start" => {
                let index = value
                    .get("index")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| invalid("interaction step has no index"))?;
                if self.steps.len() >= 128 || self.steps.contains_key(&index) {
                    return Err(invalid("too many or duplicate interaction steps"));
                }
                let step = value
                    .get("step")
                    .ok_or_else(|| invalid("interaction step is missing"))?;
                let kind = step.get("type").and_then(Value::as_str).unwrap_or("");
                if kind == "function_call" && !self.config.tools {
                    return Err(invalid("unexpected tool call"));
                }
                self.steps.insert(
                    index,
                    Step {
                        kind: kind.into(),
                        id: step.get("id").and_then(Value::as_str).unwrap_or("").into(),
                        name: step
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .into(),
                        initial: step.get("arguments").map(arguments).transpose()?,
                        ..Step::default()
                    },
                );
            }
            "step.delta" => {
                let index = value
                    .get("index")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| invalid("interaction delta has no index"))?;
                let step = self
                    .steps
                    .get_mut(&index)
                    .ok_or_else(|| invalid("interaction delta has no open step"))?;
                let delta = value
                    .get("delta")
                    .ok_or_else(|| invalid("interaction delta is missing"))?;
                match (
                    step.kind.as_str(),
                    delta.get("type").and_then(Value::as_str),
                ) {
                    ("model_output", Some("text")) => {
                        let text = delta
                            .get("text")
                            .and_then(Value::as_str)
                            .ok_or_else(|| invalid("interaction text is missing"))?;
                        events.push(ChatEvent::TextDelta { text: text.into() });
                    }
                    ("function_call", Some("arguments_delta")) => {
                        let fragment = delta
                            .get("arguments")
                            .and_then(Value::as_str)
                            .ok_or_else(|| invalid("tool argument delta is missing"))?;
                        step.append(fragment)?;
                    }
                    _ => {} // Thought text/signatures never become user-visible text.
                }
            }
            "step.stop" => {
                let index = value
                    .get("index")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| invalid("interaction stop has no index"))?;
                let step = self
                    .steps
                    .remove(&index)
                    .ok_or_else(|| invalid("interaction stop has no open step"))?;
                if step.kind == "function_call" {
                    events.push(step.event()?);
                }
            }
            "interaction.completed" => {
                if !self.steps.is_empty() {
                    return Err(invalid("interaction ended with incomplete steps"));
                }
                let status = value
                    .pointer("/interaction/status")
                    .and_then(Value::as_str)
                    .unwrap_or("completed");
                if !matches!(status, "completed" | "requires_action") {
                    return Err(invalid("interaction did not complete successfully"));
                }
                if let Some(event) = usage(
                    value.pointer("/interaction/usage/total_input_tokens"),
                    value.pointer("/interaction/usage/total_output_tokens"),
                )? {
                    events.push(event);
                }
                self.done = true;
                events.push(ChatEvent::Done {
                    stop_reason: reason(status),
                });
            }
            "error" | "interaction.failed" => return Err(invalid("interaction failed")),
            _ => {} // Forward-compatible metadata/unknown events have no authority.
        }
        Ok(events)
    }

    pub(super) fn finish(&mut self) -> Result<Vec<ChatEvent>, ProviderError> {
        if self.done {
            return Ok(Vec::new());
        }
        let mut events = Vec::new();
        if !self.line.is_empty() {
            let line = std::mem::take(&mut self.line);
            let line = std::str::from_utf8(&line).map_err(|_| invalid("stream is not UTF-8"))?;
            events.extend(self.line(line.trim_end_matches('\r'))?);
        }
        if !self.data.is_empty() {
            events.extend(self.line("")?);
        }
        self.meaningful |= events
            .iter()
            .any(|e| matches!(e, ChatEvent::TextDelta { .. } | ChatEvent::ToolCall { .. }));
        if !self.done {
            // NDJSON endpoints can explicitly use EOF termination; SSE/native
            // streams must have a terminal event to detect truncation.
            if self.config.format == CustomApiFormat::Ndjson
                && self.config.done_pointer.is_empty()
                && self.meaningful
            {
                self.done = true;
                events.push(ChatEvent::Done {
                    stop_reason: StopReason::EndTurn,
                });
            } else {
                return Err(invalid("response stream ended without completion"));
            }
        }
        Ok(events)
    }
}
