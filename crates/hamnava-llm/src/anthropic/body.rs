//! The one writer of Anthropic request bodies.
//!
//! A body is written in pieces, in the order they become known: [`head`]
//! (settings, system prompt, tools, and the image when there is one), then
//! [`image`] if it was not known yet, then [`tail`] (the user's words). Their
//! concatenation is the whole request, and JSON allows
//! whitespace between any two pieces. An ordinary request and one opened
//! ahead of the user's words both use these functions, so the model sees the
//! same bytes either way.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;

use crate::error::ProviderError;
use crate::types::{ChatPrefix, ChatRequest, ImagePayload, ToolDef};

/// Extra output tokens allowed for adaptive thinking on top of the
/// caller's `max_tokens` (which sizes the visible reply or tool call).
const THINKING_HEADROOM: u32 = 16_000;

/// Every field of the request except `messages`, which [`head`] appends.
#[derive(Serialize)]
struct Settings<'req> {
    model: &'req str,
    max_tokens: u32,
    stream: bool,
    thinking: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_config: Option<OutputConfig<'req>>,
    system: [SystemBlock<'req>; 1],
    // Tools are sent non-strict with their schema unmodified. Strict mode caps
    // requests at 20 strict tools, 24 optional params and a grammar-size budget,
    // and rejects common keywords (`maximum`, `maxLength`, open objects); the
    // agent already parses and checks every tool's arguments when it runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<&'req [ToolDef]>,
}

// The system breakpoint also covers tool definitions, which Anthropic places
// before the system prompt in its cache prefix. Never mark screenshots or turns.
#[derive(Serialize)]
struct SystemBlock<'req> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'req str,
    cache_control: Kind,
}

#[derive(Serialize)]
struct Kind {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
struct OutputConfig<'req> {
    effort: &'req str,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ContentBlock {
    Text { text: String },
    Image { source: ImageSource },
}

#[derive(Serialize)]
struct ImageSource {
    #[serde(rename = "type")]
    kind: &'static str,
    media_type: &'static str,
    data: String,
}

fn json(value: &impl Serialize) -> Result<Vec<u8>, ProviderError> {
    serde_json::to_vec(value).map_err(|err| ProviderError::BadResponse(err.to_string()))
}

/// What can be sent before the user's words are known: everything up to and
/// including the image, or up to the first content block when there is none.
pub(super) fn head(
    model: &str,
    effort: &str,
    prefix: &ChatPrefix,
) -> Result<Vec<u8>, ProviderError> {
    let thinks = !effort.is_empty();
    let mut bytes = json(&Settings {
        model,
        // Thinking counts against max_tokens: without headroom a hard request
        // can spend the caller's whole budget thinking and return nothing.
        max_tokens: if thinks {
            prefix.max_tokens.saturating_add(THINKING_HEADROOM)
        } else {
            prefix.max_tokens
        },
        stream: true,
        thinking: Kind {
            kind: if thinks { "adaptive" } else { "disabled" },
        },
        output_config: thinks.then_some(OutputConfig { effort }),
        system: [SystemBlock {
            kind: "text",
            text: &prefix.system_prompt,
            cache_control: Kind { kind: "ephemeral" },
        }],
        tools: prefix.tool_schema.as_deref(),
    })?;
    // Reopen the settings object to add the message.
    bytes.pop();
    bytes.extend_from_slice(br#","messages":[{"role":"user","content":["#);
    if let Some(payload) = &prefix.image {
        bytes.extend(image(payload)?);
    }
    Ok(bytes)
}

/// The image block and the comma that separates it from the text block.
pub(super) fn image(image: &ImagePayload) -> Result<Vec<u8>, ProviderError> {
    let mut bytes = json(&ContentBlock::Image {
        source: ImageSource {
            kind: "base64",
            media_type: "image/jpeg",
            data: STANDARD.encode(&image.jpeg_bytes),
        },
    })?;
    bytes.push(b',');
    Ok(bytes)
}

/// The user's words and everything after them.
pub(super) fn tail(req: &ChatRequest) -> Result<Vec<u8>, ProviderError> {
    let mut text = String::new();
    if let Some(memory) = &req.memory_context {
        text.push_str(memory);
        text.push('\n');
    }
    text.push_str(&req.user_turn);
    let mut bytes = json(&ContentBlock::Text { text })?;
    bytes.extend_from_slice(b"]}]}");
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn base_request() -> ChatRequest {
        ChatRequest {
            system_prompt: "you are \"hamnava\"\n".to_string(),
            memory_context: None,
            user_turn: "hi".to_string(),
            image: None,
            tool_schema: None,
            max_tokens: 4096,
        }
    }

    fn open(req: &ChatRequest) -> Vec<u8> {
        head("m", "low", &ChatPrefix::of(req)).unwrap()
    }

    fn whole(model: &str, effort: &str, req: &ChatRequest) -> Value {
        let mut bytes = head(model, effort, &ChatPrefix::of(req)).unwrap();
        bytes.extend(tail(req).unwrap());
        serde_json::from_slice(&bytes).unwrap()
    }

    fn full_request() -> ChatRequest {
        let mut req = base_request();
        req.memory_context = Some("private recalled memory".into());
        req.image = Some(ImagePayload {
            jpeg_bytes: vec![1, 2, 3],
            width: 10,
            height: 10,
        });
        req.tool_schema = Some(vec![ToolDef {
            name: "observe".into(),
            description: "Look at the \"screen\"".into(),
            input_schema: json!({"type": "object", "maxProperties": 1}),
        }]);
        req
    }

    #[test]
    fn a_full_request_carries_every_field_with_the_image_before_the_text() {
        assert_eq!(
            whole("claude-opus-5", "high", &full_request()),
            json!({
                "model": "claude-opus-5",
                "max_tokens": 20_096,
                "stream": true,
                "thinking": {"type": "adaptive"},
                "output_config": {"effort": "high"},
                "system": [{
                    "type": "text",
                    "text": "you are \"hamnava\"\n",
                    "cache_control": {"type": "ephemeral"},
                }],
                "tools": [{
                    "name": "observe",
                    "description": "Look at the \"screen\"",
                    "input_schema": {"type": "object", "maxProperties": 1},
                }],
                "messages": [{"role": "user", "content": [
                    {"type": "image", "source": {
                        "type": "base64", "media_type": "image/jpeg", "data": "AQID",
                    }},
                    {"type": "text", "text": "private recalled memory\nhi"},
                ]}],
            })
        );
    }

    #[test]
    fn auxiliary_calls_can_disable_thinking_for_small_vision_models() {
        assert_eq!(
            whole("claude-haiku-4-5", "", &base_request()),
            json!({
                "model": "claude-haiku-4-5",
                "max_tokens": 4096,
                "stream": true,
                "thinking": {"type": "disabled"},
                "system": [{
                    "type": "text",
                    "text": "you are \"hamnava\"\n",
                    "cache_control": {"type": "ephemeral"},
                }],
                "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}]}],
            })
        );
    }

    #[test]
    fn the_head_does_not_depend_on_memory_or_the_user_turn() {
        let req = full_request();
        let mut next = req.clone();
        next.user_turn = "next turn".into();
        next.memory_context = None;
        assert_eq!(open(&req), open(&next));
    }

    #[test]
    fn an_image_that_follows_later_lands_in_the_same_place() {
        let mut req = full_request();
        let with_image = open(&req);
        let payload = req.image.take().unwrap();
        assert_eq!([open(&req), image(&payload).unwrap()].concat(), with_image);
    }

    #[test]
    fn tools_are_sent_non_strict_with_schema_unmodified() {
        let schema = json!({"type": "object",
            "properties": {"n": {"type": "number", "minimum": 0, "maximum": 1}}});
        let mut request = base_request();
        request.tool_schema = Some(
            (0..25)
                .map(|i| ToolDef {
                    name: format!("t{i}"),
                    description: String::new(),
                    input_schema: schema.clone(),
                })
                .collect(),
        );
        let body = whole("m", "", &request);
        for tool in body["tools"].as_array().unwrap() {
            assert!(tool.get("strict").is_none());
            assert_eq!(tool["input_schema"], schema);
        }
    }

    proptest::proptest! {
        #[test]
        fn any_text_round_trips_even_with_spaces_between_the_pieces(
            system in proptest::prelude::any::<String>(),
            user in proptest::prelude::any::<String>(),
            memory in proptest::option::of(proptest::prelude::any::<String>()),
            jpeg in proptest::option::of(proptest::collection::vec(proptest::prelude::any::<u8>(), 0..64)),
            spaces in 0_usize..12,
        ) {
            let mut req = base_request();
            req.system_prompt.clone_from(&system);
            req.user_turn.clone_from(&user);
            req.memory_context.clone_from(&memory);
            req.image = jpeg.map(|jpeg_bytes| ImagePayload { jpeg_bytes, width: 1, height: 1 });

            let plain = whole("m", "low", &req);
            let padded = [
                open(&req),
                vec![b' '; spaces],
                tail(&req).unwrap(),
            ]
            .concat();

            proptest::prop_assert_eq!(&serde_json::from_slice::<Value>(&padded).unwrap(), &plain);
            proptest::prop_assert_eq!(plain["system"][0]["text"].as_str(), Some(system.as_str()));
            let text = memory.map_or_else(|| user.clone(), |memory| format!("{memory}\n{user}"));
            let content = plain["messages"][0]["content"].as_array().unwrap();
            proptest::prop_assert_eq!(content.last().unwrap()["text"].as_str(), Some(text.as_str()));
        }
    }
}
