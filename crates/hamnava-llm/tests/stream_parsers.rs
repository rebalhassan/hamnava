//! §11 "Integration | Provider stream parsers" — each backend's wire
//! format decoded from a captured fixture, no live HTTP call. Satisfies
//! `DESIGN_Core.md` §12's M3 exit criterion: "all three stream-parser
//! fixture suites pass."

use bytes::Bytes;
use futures_util::{stream, StreamExt};

use hamnava_llm::testing_internal::{
    anthropic_parse_fixture, ollama_parse_fixture, openai_compat_parse_fixture,
};
use hamnava_llm::{ChatEvent, StopReason};

fn fixture_stream(
    bytes: &'static [u8],
) -> impl futures_core::Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static {
    stream::iter(vec![Ok(Bytes::from_static(bytes))])
}

#[tokio::test]
async fn ollama_fixture_yields_text_tool_call_and_done() {
    let fixture = include_bytes!("fixtures/ollama_stream.ndjson");
    let mut events = ollama_parse_fixture(fixture_stream(fixture));

    let mut saw_text = false;
    let mut saw_tool_call = false;
    let mut saw_done = false;

    while let Some(event) = events.next().await {
        match event.expect("fixture parses cleanly") {
            ChatEvent::TextDelta { .. } => saw_text = true,
            ChatEvent::ToolCall { name, .. } => {
                assert_eq!(name, "calculator");
                saw_tool_call = true;
            }
            ChatEvent::Done { stop_reason } => {
                assert_eq!(stop_reason, StopReason::EndTurn);
                saw_done = true;
            }
            _ => {}
        }
    }

    assert!(saw_text && saw_tool_call && saw_done);
}

#[tokio::test]
async fn anthropic_fixture_yields_started_text_and_done() {
    let fixture = include_bytes!("fixtures/anthropic_stream.sse");
    let mut events = anthropic_parse_fixture(fixture_stream(fixture));

    let mut saw_started = false;
    let mut saw_text = false;
    let mut saw_done = false;

    while let Some(event) = events.next().await {
        match event.expect("fixture parses cleanly") {
            ChatEvent::Started { .. } => saw_started = true,
            ChatEvent::TextDelta { .. } => saw_text = true,
            ChatEvent::Done { stop_reason } => {
                assert_eq!(stop_reason, StopReason::EndTurn);
                saw_done = true;
            }
            _ => {}
        }
    }

    assert!(saw_started && saw_text && saw_done);
}

#[tokio::test]
async fn openai_compat_fixture_yields_text_and_done() {
    let fixture = include_bytes!("fixtures/openai_compat_stream.sse");
    let mut events = openai_compat_parse_fixture(fixture_stream(fixture));

    let mut chunks = Vec::new();
    while let Some(event) = events.next().await {
        chunks.push(event.expect("fixture parses cleanly"));
    }

    assert!(chunks
        .iter()
        .any(|e| matches!(e, ChatEvent::TextDelta { .. })));
    assert!(matches!(
        chunks.last(),
        Some(ChatEvent::Done {
            stop_reason: StopReason::EndTurn
        })
    ));
}

async fn collect_openai_compat(sse: &'static str) -> Vec<ChatEvent> {
    let mut events = openai_compat_parse_fixture(fixture_stream(sse.as_bytes()));
    let mut chunks = Vec::new();
    while let Some(event) = events.next().await {
        chunks.push(event.expect("fixture parses cleanly"));
    }
    chunks
}

#[tokio::test]
async fn openai_compat_emits_tool_calls_when_backend_finishes_with_stop() {
    let chunks = collect_openai_compat(concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"click\",\"arguments\":\"{\\\"x\\\":\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"1}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    ))
    .await;
    assert!(chunks.iter().any(|e| matches!(
        e,
        ChatEvent::ToolCall { id, name, input } if id == "call_1" && name == "click" && input["x"] == 1
    )));
    assert!(matches!(
        chunks.last(),
        Some(ChatEvent::Done {
            stop_reason: StopReason::ToolUse
        })
    ));
}

#[tokio::test]
async fn openai_compat_emits_a_tool_call_once_the_next_one_starts() {
    let chunks = collect_openai_compat(concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"a\",\"function\":{\"name\":\"wait\",\"arguments\":\"{}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"b\",\"function\":{\"name\":\"done\",\"arguments\":\"{\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"marker\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"function\":{\"arguments\":\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n",
    ))
    .await;
    let position = |wanted: &str| {
        chunks.iter().position(|e| match e {
            ChatEvent::ToolCall { id, .. } => id == wanted,
            ChatEvent::TextDelta { text } => text == wanted,
            _ => false,
        })
    };
    let (a, marker, b) = (position("a"), position("marker"), position("b"));
    assert!(
        a.is_some() && a < marker,
        "the first call is emitted as soon as it is whole"
    );
    assert!(marker < b, "the last call waits for the reply to finish");
    assert!(matches!(
        chunks.last(),
        Some(ChatEvent::Done {
            stop_reason: StopReason::ToolUse
        })
    ));
}

#[tokio::test]
async fn openai_compat_emits_tool_calls_when_stream_ends_without_finish_reason() {
    let chunks = collect_openai_compat(concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_2\",\"function\":{\"name\":\"scroll\",\"arguments\":\"\"}}]}}]}\n\n",
        "data: [DONE]\n\n",
    ))
    .await;
    assert!(chunks
        .iter()
        .any(|e| matches!(e, ChatEvent::ToolCall { name, .. } if name == "scroll")));
    assert!(matches!(
        chunks.last(),
        Some(ChatEvent::Done {
            stop_reason: StopReason::ToolUse
        })
    ));
}

#[tokio::test]
async fn openai_compat_reads_null_lists_as_empty() {
    let chunks = collect_openai_compat(concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\",\"tool_calls\":null},\"finish_reason\":null}],\"usage\":null}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":null,\"tool_calls\":null},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    ))
    .await;
    assert!(chunks
        .iter()
        .any(|e| matches!(e, ChatEvent::TextDelta { text } if text == "Hi")));
}

#[tokio::test]
async fn openai_compat_reports_an_error_sent_inside_the_stream() {
    for sse in [
        "data: {\"error\":{\"code\":502,\"message\":\"upstream died\"},\"choices\":[{\"delta\":{\"content\":\"\"},\"finish_reason\":\"error\"}]}\n\n",
        "data: {\"error\":{\"message\":\"upstream died\"}}\n\ndata: [DONE]\n\n",
        "data: {\"error\":\"upstream died\"}\n\ndata: [DONE]\n\n",
    ] {
        let events: Vec<_> = openai_compat_parse_fixture(fixture_stream(sse.as_bytes()))
            .collect()
            .await;
        let failure = events.last().and_then(|event| event.as_ref().err());
        assert!(
            failure.is_some_and(|error| error.to_string().contains("upstream died")),
            "{events:?}"
        );
    }
}

#[tokio::test]
async fn ollama_reports_an_error_sent_inside_the_stream() {
    let sse = b"{\"error\":\"model runner stopped\"}\n";
    let events: Vec<_> = ollama_parse_fixture(fixture_stream(sse)).collect().await;
    let failure = events.last().and_then(|event| event.as_ref().err());
    assert!(
        failure.is_some_and(|error| error.to_string().contains("model runner stopped")),
        "{events:?}"
    );
}

#[tokio::test]
async fn ollama_keeps_a_character_split_across_two_network_reads() {
    let line = "{\"message\":{\"content\":\"café\"},\"done\":false}\n{\"done\":true}\n".as_bytes();
    for split in 1..line.len() {
        let (first, second) = line.split_at(split);
        let reads = vec![
            Ok(Bytes::from_static(first)),
            Ok(Bytes::from_static(second)),
        ];
        let mut events = ollama_parse_fixture(stream::iter(reads));
        let mut text = String::new();
        while let Some(event) = events.next().await {
            if let ChatEvent::TextDelta { text: delta } = event.expect("parses cleanly") {
                text.push_str(&delta);
            }
        }
        assert_eq!(text, "caf\u{e9}", "split at byte {split}");
    }
}
