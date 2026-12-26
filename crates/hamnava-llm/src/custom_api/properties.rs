//! Property tests for structural substitution and arbitrary wire chunk boundaries.
use super::*;
use proptest::prelude::*;
use serde_json::json;

proptest! {
    #[test]
    fn user_text_never_changes_request_structure(text in ".{0,1024}") {
        let config = CustomApiConfig { endpoint: "https://example.com/infer".into(), ..CustomApiConfig::default() };
        let request = ChatRequest { system_prompt: "fixed safety rules".into(), user_turn: text.clone(),
            memory_context: None, image: None, tool_schema: None, max_tokens: 256 };
        let body = build_request(&config, &request).unwrap();
        prop_assert_eq!(&body["input"], &json!(text));
        prop_assert_eq!(&body["system"], &json!("fixed safety rules"));
        prop_assert_eq!(body.as_object().unwrap().len(), 5);
    }

    #[test]
    fn sse_unicode_and_json_survive_arbitrary_chunk_boundaries(text in ".{1,256}", chunk_size in 1usize..128) {
        let config = CustomApiConfig { format: CustomApiFormat::Sse, ..CustomApiConfig::default() };
        let wire = format!("data: {}\r\n\r\ndata: [DONE]\r\n\r\n", json!({"text":text}));
        let mut decoder = StreamDecoder::new(config);
        let mut recovered = String::new();
        for bytes in wire.as_bytes().chunks(chunk_size) {
            for event in decoder.feed(bytes).unwrap() {
                if let ChatEvent::TextDelta { text } = event { recovered.push_str(&text); }
            }
        }
        decoder.finish().unwrap();
        prop_assert_eq!(recovered, text);
    }
}
