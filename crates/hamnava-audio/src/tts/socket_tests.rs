use super::*;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

struct ScriptedWire {
    sent: Arc<Mutex<Vec<Value>>>,
    replies: VecDeque<Result<Option<String>, TtsError>>,
}
#[async_trait]
impl WireSocket for ScriptedWire {
    async fn send(&mut self, message: Zeroizing<String>) -> Result<(), TtsError> {
        self.sent
            .lock()
            .unwrap()
            .push(serde_json::from_str(&message).unwrap());
        Ok(())
    }
    async fn next(&mut self) -> Result<Option<String>, TtsError> {
        self.replies.pop_front().unwrap_or(Ok(None))
    }
}
fn socket(replies: Vec<Value>) -> (ElevenLabsSocket, Arc<Mutex<Vec<Value>>>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let wire = ScriptedWire {
        sent: sent.clone(),
        replies: replies
            .into_iter()
            .map(|reply| Ok(Some(reply.to_string())))
            .collect(),
    };
    (ElevenLabsSocket::new(Box::new(wire)), sent)
}
fn text(raw: &str) -> SpokenText {
    SpokenText::from_reply(raw.into()).unwrap().unwrap()
}

#[tokio::test]
async fn sentences_are_flushed_in_order_after_one_opening_space() {
    let (mut socket, sent) = socket(vec![]);
    assert!(sent.lock().unwrap().is_empty(), "opening sends nothing");
    socket.send(&text("Hello **there**.")).await.unwrap();
    socket.send(&text("Second.")).await.unwrap();
    socket.finish().await.unwrap();
    assert_eq!(
        *sent.lock().unwrap(),
        [
            json!({"text":" "}),
            json!({"text":"Hello there. ","flush":true}),
            json!({"text":"Second. ","flush":true}),
            json!({"text":""}),
        ]
    );
}

#[tokio::test]
async fn audio_is_decoded_and_only_a_final_after_the_end_of_text_ends_it() {
    let (mut socket, _) = socket(vec![
        json!({"audio":"AAECAw==","isFinal":null,"alignment":{"chars":["H"]}}),
        json!({"audio":null,"isFinal":true}),
        json!({"audio":"BAU=","alignment":null}),
        json!({"isFinal":true}),
        json!({"audio":"BgcI"}),
    ]);
    assert_eq!(
        socket.next().await.unwrap().unwrap().as_ref(),
        &[0, 1, 2, 3]
    );
    assert_eq!(socket.next().await.unwrap().unwrap().as_ref(), &[4, 5]);
    socket.finish().await.unwrap();
    assert!(socket.next().await.unwrap().is_none());
}

#[tokio::test]
async fn hanging_up_is_an_end_only_after_the_text_ended() {
    let (mut open, _) = socket(vec![]);
    assert_eq!(open.next().await.err(), Some(TtsError::Network));
    let (mut finished, _) = socket(vec![]);
    finished.finish().await.unwrap();
    assert!(finished.next().await.unwrap().is_none());
}

#[tokio::test]
async fn provider_errors_are_categorized_without_their_text() {
    for (reply, expected) in [
        (
            json!({"message":"SECRET_REPLY","error":"quota_exceeded","code":1008}),
            TtsError::RateLimited,
        ),
        (
            json!({"message":"SECRET_REPLY","error":"missing_permissions"}),
            TtsError::Permission,
        ),
        (
            json!({"message":"SECRET_REPLY","error":"SECRET_REPLY"}),
            TtsError::Network,
        ),
        (json!({"message":"SECRET_REPLY"}), TtsError::Network),
        (json!({"audio":"not base64 !"}), TtsError::MalformedAudio),
        (json!("SECRET_REPLY"), TtsError::MalformedAudio),
    ] {
        let (mut socket, _) = socket(vec![reply]);
        let error = socket.next().await.unwrap_err();
        assert_eq!(error, expected);
        assert!(!format!("{error:?} {error}").contains("SECRET_REPLY"));
    }
}
