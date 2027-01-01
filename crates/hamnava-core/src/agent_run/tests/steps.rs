//! The planned steps on the permission card.

use super::*;

#[tokio::test]
async fn the_card_lists_the_whole_sequence() {
    let plan = [
        (
            "click_on",
            json!({"description": "Notes edit", "button": "left", "count": "1"}),
        ),
        ("type_text", json!({"text": "hello"})),
        ("wait", json!({"ms": 100})),
        ("press_keys", json!({"chord": "Ctrl+S"})),
        ("done", json!({"summary": "saved"})),
    ];
    let mut events: Vec<_> = plan
        .into_iter()
        .map(|(name, input)| ChatEvent::ToolCall {
            id: format!("c-{name}"),
            name: name.into(),
            input,
        })
        .collect();
    events.push(ChatEvent::Done {
        stop_reason: StopReason::ToolUse,
    });
    let script = vec![
        MockResponse::Events(events),
        call("done", json!({"summary": "stopped"})),
    ];
    let out = run(script, false, true).await;
    let cards: Vec<_> = out
        .msgs
        .iter()
        .filter_map(|m| match m {
            RunMsg::Event(CoreEvent::ConfirmRequested { steps, .. }) => Some(steps.as_ref()),
            _ => None,
        })
        .collect();
    assert_eq!(
        cards,
        [["Click “Notes edit”", "Type “hello”", "Press Ctrl+S"]]
    );
    assert!(out.typed.is_empty(), "denied, so nothing was typed");
}
