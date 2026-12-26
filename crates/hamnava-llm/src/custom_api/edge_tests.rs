use super::*;
use serde_json::json;

#[test]
fn completion_without_a_reply_is_not_reported_as_success() {
    let mut decoder = StreamDecoder::new(CustomApiConfig {
        format: CustomApiFormat::Sse,
        ..CustomApiConfig::default()
    });
    assert!(decoder.feed(b"data: [DONE]\n\n").is_err());
    let mut decoder = StreamDecoder::new(CustomApiConfig::zai());
    assert!(decoder
        .feed(b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n")
        .is_err());
}

#[test]
fn tool_templates_cannot_drop_names_or_argument_schemas() {
    let config = CustomApiConfig {
        endpoint: "https://example.com/infer".into(),
        tools: true,
        tool_template: "{}".into(),
        ..CustomApiConfig::default()
    };
    assert!(config.validate().is_err());
}

#[test]
fn ndjson_and_sse_map_text_and_completion_with_fragmented_utf8() {
    for format in [CustomApiFormat::Ndjson, CustomApiFormat::Sse] {
        let config = CustomApiConfig {
            format,
            done_pointer: "/done".into(),
            ..CustomApiConfig::default()
        };
        let frames = [json!({"text":"héllo"}), json!({"text":" 世界","done":true})];
        let wire = frames
            .into_iter()
            .map(|v| {
                if format == CustomApiFormat::Ndjson {
                    format!("{v}\n")
                } else {
                    format!("data: {v}\n\n")
                }
            })
            .collect::<String>();
        let mut decoder = StreamDecoder::new(config);
        let mut text = String::new();
        for byte in wire.as_bytes() {
            for event in decoder.feed(&[*byte]).unwrap() {
                if let ChatEvent::TextDelta { text: delta } = event {
                    text.push_str(&delta);
                }
            }
        }
        assert!(decoder.finish().is_ok());
        assert_eq!(text, "héllo 世界");
    }
}

#[test]
fn native_json_decoders_extract_complete_tools_and_skip_thoughts() {
    let gemini = json!({"status":"requires_action", "steps":[
        {"type":"thought","content":[{"type":"text","text":"not user-visible"}]},
        {"type":"function_call","id":"1","name":"observe","arguments":{}}
    ]});
    let events = decode_json(&CustomApiConfig::gemini(), &gemini).unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, ChatEvent::ToolCall { .. }))
            .count(),
        1
    );
    assert!(!events
        .iter()
        .any(|e| matches!(e, ChatEvent::TextDelta { .. })));
    let zai = json!({"choices":[{"message":{"content":null,"tool_calls":[{"id":"1","function":{"name":"observe","arguments":{}}}]},"finish_reason":"tool_calls"}]});
    assert!(decode_json(&CustomApiConfig::zai(), &zai).is_ok());
}

#[test]
fn token_overflow_and_invalid_tool_json_are_rejected_without_echoing_input() {
    let config = CustomApiConfig {
        input_tokens_pointer: "/usage/input".into(),
        ..CustomApiConfig::default()
    };
    assert!(decode_json(&config, &json!({"text":"ok","usage":{"input":u64::MAX}})).is_err());
    let config = CustomApiConfig {
        tools: true,
        ..CustomApiConfig::default()
    };
    let error = decode_json(&config, &json!({"text":"ok","tool_calls":[{"name":"observe","arguments":"SENSITIVE_INVALID_ARGUMENTS"}]})).unwrap_err();
    assert!(!error.to_string().contains("SENSITIVE_INVALID_ARGUMENTS"));
}
